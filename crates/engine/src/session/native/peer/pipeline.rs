use super::*;
use tokio::task::JoinSet;
use torrent::Lease;

const CHECK_BATCH_BYTES: usize = 1 << 20;
const MIN_BATCH_PIECE: usize = 64 << 10;
const CHECK_DELAY: Duration = Duration::from_millis(1);

pub(in crate::session::native) struct Piece {
    lease: Lease,
    data: memory::PieceBuffer,
}

// The primary retains its buffer. A backup takes one snapshot outside the
// torrent lock so either peer can still finish independently on disconnect.
pub(in crate::session::native) struct Partial {
    data: Option<memory::PieceBuffer>,
    blocks: Vec<bool>,
    received: usize,
}

impl Partial {
    pub(in crate::session::native) fn progress(&self) -> (usize, usize) {
        (self.received, self.blocks.len() - self.received)
    }

    fn inherit(&mut self, source: &Self) {
        let Some(src) = &source.data else { return };
        let dst = self.data.as_mut().unwrap();
        for (i, &done) in source.blocks.iter().enumerate() {
            if done {
                let start = i * BLOCK;
                let end = (start + BLOCK).min(src.len());
                dst[start..end].copy_from_slice(&src[start..end]);
                self.blocks[i] = true;
                self.received += 1;
            }
        }
    }
}

struct Download {
    lease: Lease,
    requested: usize,
    len: usize,
    inherited: bool,
    partial: Arc<Mutex<Partial>>,
}

impl Piece {
    fn verify(self) -> Result<Option<usize>> {
        let i = self.lease.i;
        let published = self.lease.commit(&self.data)?;
        Ok(published.then_some(i))
    }

    fn verify_batch(batch: Vec<Self>) -> Result<Verified> {
        #[cfg(feature = "bench")]
        if let Some(first) = batch.first() {
            use storage::BenchWriter::*;
            let store = &first.lease.owner().store;
            match &store.writer {
                Adaptive(policy) => {
                    if Self::eligible(&batch, store.layout.size)
                        && policy.lock().enabled(Instant::now())
                    {
                        return Self::verify_runs(batch);
                    }
                }
                Prehash | Grouped | Vectored => return Self::verify_runs(batch),
                Locked(_) | Threaded(_) => return Self::verify_serial(batch),
                Ordinary | Mapped(_) => {}
            }
        }
        batch
            .into_iter()
            .filter_map(|piece| piece.verify().transpose())
            .collect()
    }

    #[cfg(feature = "bench")]
    fn eligible(batch: &[Self], size: usize) -> bool {
        size >= prehash::MIN_SIZE
            && batch.len() > 1
            && batch.iter().map(|p| p.data.len()).sum::<usize>() == CHECK_BATCH_BYTES
            && batch
                .windows(2)
                .all(|pair| pair[0].lease.i + 1 == pair[1].lease.i)
    }

    #[cfg(feature = "bench")]
    fn verify_serial(mut batch: Vec<Self>) -> Result<Verified> {
        let total = batch.len();
        let valid = batch.iter().take_while(|p| p.lease.valid(&p.data)).count();
        ensure!(valid != 0, "piece hash mismatch");
        batch.truncate(valid);
        let torrent = Arc::clone(batch[0].lease.owner());
        let start = Instant::now();
        let result = match &torrent.store.writer {
            storage::BenchWriter::Locked(lock) => {
                let _guard = lock.lock();
                Self::write_verified(batch, start)
            }
            storage::BenchWriter::Threaded(queue) => queue.submit(batch, start),
            _ => unreachable!(),
        }?;
        ensure!(total == valid, "piece hash mismatch");
        Ok(result)
    }

    #[cfg(feature = "bench")]
    pub(in crate::session::native) fn write_verified(
        batch: Vec<Self>,
        start: Instant,
    ) -> Result<Verified> {
        writer::record_wait(start);
        let mut published = Vec::new();
        for p in batch {
            if p.lease.write_verified(&p.data)? {
                published.push(p.lease.i);
            }
        }
        Ok(published)
    }

    #[cfg(feature = "bench")]
    fn verify_runs(batch: Vec<Self>) -> Result<Verified> {
        use std::io::IoSlice;
        let mut buffers = [IoSlice::new(&[]); CHECK_BATCH_BYTES / MIN_BATCH_PIECE];
        for run in batch.chunk_by(|a, b| a.lease.i + 1 == b.lease.i) {
            for (buf, piece) in buffers.iter_mut().zip(run) {
                *buf = IoSlice::new(&piece.data);
            }
            run[0].lease.commit_run(&mut buffers[..run.len()])?;
        }
        Ok(batch.into_iter().map(|p| p.lease.i).collect())
    }
}

pub(in crate::session::native) type Verified = Vec<usize>;

#[derive(Default)]
pub(super) struct Pipeline {
    pieces: Vec<Download>,
    first_ogg_piece: bool,
    seen_demand: usize,
    pub(super) draining: bool,
    pub(super) pending: usize,
    window: scheduler::Window,
    pub(super) retry: Option<torrent::Retry>,
    cancelled: std::collections::VecDeque<(usize, usize, usize)>,
    pub(super) checks: JoinSet<Result<Verified>>,
    batch: Vec<Piece>,
    pub(super) deadline: Option<Instant>,
}

impl Pipeline {
    pub(super) fn new(n: &Native, layout: &Layout) -> Self {
        let mut pipe = Self::default();
        pipe.window.playback = n.playback_bps.is_some();
        // A peer can fill its first queue before the player sends its first HTTP request.
        if n.http.is_some()
            && let [file] = layout.files.as_slice()
            && mime_guess::from_path(&file.path).first_raw() == Some("audio/ogg")
        {
            pipe.window.start_small();
            pipe.first_ogg_piece = layout.piece < 64 << 10;
        }
        pipe
    }

    pub(super) fn choke(&mut self) {
        self.pieces.clear();
        self.pending = 0;
        self.window.idle();
        self.retry = None;
    }

    pub(super) fn has_batch(&self) -> bool {
        !self.batch.is_empty()
    }

    pub(super) fn set_limit(&mut self, limit: usize) {
        self.window.set_limit(limit);
    }

    pub(super) fn target(&self) -> usize {
        self.window.target()
    }

    pub(super) fn request(
        &mut self,
        t: &Arc<Torrent>,
        addr: network::Endpoint,
        bits: &[u8],
        fast: &mut fast::Fast,
        choked: bool,
        out: &mut Vec<u8>,
    ) {
        self.retry = None;
        let l = &t.store.layout;
        let mut max_pieces = ((2 << 20) / l.piece).clamp(1, 128);
        // A large piece that spans a progress interval can leave a slow link
        // idle at the boundary. Borrow the second buffer only if verification
        // isn't using it. The adaptive block window still bounds requests.
        if max_pieces == 1
            && self.checks.is_empty()
            && self
                .pieces
                .first()
                .is_some_and(|p| p.lease.reported_progress)
        {
            max_pieces = 2;
        }
        if self.first_ogg_piece {
            max_pieces = 1;
        }
        while self.pending < self.window.target() {
            let needs_piece = self
                .pieces
                .last()
                .is_none_or(|p| p.requested == p.len.div_ceil(BLOCK));
            // Check once per blocked playback read, not once per block. Keep
            // the partial download and outstanding replies while serving the seek.
            let interrupt = if !needs_piece
                && self.pieces.len() == 1
                && !self.draining
                && self.checks.is_empty()
            {
                let demand = t.playback_demands.load(Relaxed);
                if demand != self.seen_demand {
                    self.seen_demand = demand;
                    Some(t.progress.lock())
                } else {
                    None
                }
            } else {
                None
            };
            let interrupt =
                interrupt.filter(|p| p.pending_read(|i| fast.available(bits, i, choked)));
            if needs_piece || interrupt.is_some() {
                if self.draining || (needs_piece && self.pieces.len() >= max_pieces) {
                    break;
                }
                let mut progress = interrupt.unwrap_or_else(|| t.progress.lock());
                self.window.playback = progress.picker.ahead.rate().is_some();
                if let Some(i) = fast.suggested
                    && fast.available(bits, i, choked)
                {
                    fast.suggested = None;
                    progress.suggest(i);
                }
                let Some(mut lease) = t.reserve_from(
                    &mut progress,
                    addr,
                    Some(self.window.delivery(self.pending)),
                    |i| fast.available(bits, i, choked),
                    &mut self.retry,
                ) else {
                    if !needs_piece {
                        continue;
                    }
                    break;
                };
                let len = l.len(lease.i);
                let partial = Arc::new(Mutex::new(Partial {
                    data: lease.buffer.take(),
                    received: 0,
                    blocks: vec![false; len.div_ceil(BLOCK)],
                }));
                let source = if len > BLOCK || self.window.playback {
                    progress.picker.track_partial(lease.i, addr, &partial)
                } else {
                    None
                };
                drop(progress);
                let inherited = source.is_some();
                if let Some(source) = source {
                    partial.lock().inherit(&source.lock());
                }
                self.pieces.push(Download {
                    lease,
                    len,
                    partial,
                    inherited,
                    requested: 0,
                });
            }
            let p = self.pieces.last_mut().unwrap();
            if choked && !fast.allowed.contains(&p.lease.i) {
                break;
            }
            if p.inherited && p.partial.lock().blocks[p.requested] {
                p.requested += 1;
                continue;
            }
            let start = p.requested * BLOCK;
            out.put_u32(13);
            out.push(6);
            out.put_u32(p.lease.i as u32);
            out.put_u32(start as u32);
            out.put_u32(BLOCK.min(p.len - start) as u32);
            self.pending += 1;
            p.requested += 1;
        }
        if self.pending == 0 {
            self.window.idle();
        } else {
            self.window.start(Instant::now());
        }
    }

    pub(super) fn cancel(&mut self, index: usize, out: &mut Vec<u8>) -> bool {
        self.cancel_except(index, out, None)
    }

    fn cancel_except(&mut self, index: usize, out: &mut Vec<u8>, rejected: Option<usize>) -> bool {
        let Some(pos) = self.pieces.iter().position(|p| p.lease.i == index) else {
            return false;
        };
        let p = self.pieces.remove(pos);
        let partial = p.partial.lock();
        for (b, &done) in partial.blocks.iter().take(p.requested).enumerate() {
            if done || rejected == Some(b) {
                continue;
            }
            let start = b * BLOCK;
            let len = BLOCK.min(p.len - start);
            out.put_u32(13);
            out.push(8);
            out.put_u32(index as u32);
            out.put_u32(start as u32);
            out.put_u32(len as u32);
            self.pending -= 1;
            // Responses already on the wire may arrive after CANCEL.
            if self.cancelled.len() == 256 {
                self.cancelled.pop_front();
            }
            self.cancelled.push_back((index, start, len));
        }
        true
    }

    pub(super) fn reject(&mut self, msg: &[u8], out: &mut Vec<u8>) -> Result<bool> {
        let (i, start, len) = (word(msg, 1), word(msg, 5), word(msg, 9));
        if let Some(at) = self.cancelled.iter().position(|&b| b == (i, start, len)) {
            self.cancelled.swap_remove_back(at);
            return Ok(false);
        }
        let p = self
            .pieces
            .iter_mut()
            .find(|p| p.lease.i == i)
            .context("unsolicited reject")?;
        let partial = p.partial.lock();
        let block = start / BLOCK;
        ensure!(
            start.is_multiple_of(BLOCK)
                && block < p.requested
                && !partial.blocks[block]
                && len == BLOCK.min(p.len - start),
            "invalid reject"
        );
        drop(partial);
        self.pending -= 1;
        self.cancel_except(i, out, Some(block));
        Ok(true)
    }

    pub(super) fn accept(&mut self, msg: &[u8]) -> Result<Option<Piece>> {
        let (i, offset) = (word(msg, 1), word(msg, 5));
        let Some(pos) = self.pieces.iter().position(|p| p.lease.i == i) else {
            if let Some(at) = self
                .cancelled
                .iter()
                .position(|&block| block == (i, offset, msg.len() - 9))
            {
                self.cancelled.swap_remove_back(at);
                return Ok(None);
            }
            bail!("unsolicited piece");
        };
        let p = &mut self.pieces[pos];
        let mut partial = p.partial.lock();
        let block = offset / BLOCK;
        ensure!(
            offset.is_multiple_of(BLOCK)
                && block < p.requested
                && !partial.blocks[block]
                && msg.len() - 9 == BLOCK.min(p.len - offset),
            "invalid block"
        );
        partial.data.as_mut().unwrap()[offset..offset + msg.len() - 9].copy_from_slice(&msg[9..]);
        partial.received += 1;
        partial.blocks[block] = true;
        let complete = partial.received == partial.blocks.len();
        let data = if complete { partial.data.take() } else { None };
        drop(partial);
        let now = Instant::now();
        p.lease.progressed(now);
        self.window.received(now);
        self.pending -= 1;
        Ok(data.map(|data| Piece {
            lease: self.pieces.remove(pos).lease,
            data,
        }))
    }

    fn verified(&mut self, i: usize, out: &mut Vec<u8>) {
        out.put_u32(5);
        out.push(4);
        out.put_u32(i as u32);
    }

    pub(super) fn recycle(&mut self, batch: Verified, out: &mut Vec<u8>) {
        for piece in batch {
            self.verified(piece, out);
        }
    }

    pub(super) async fn dispatch(&mut self, piece_len: usize, out: &mut Vec<u8>) -> Result<()> {
        self.deadline = None;
        let batch = std::mem::take(&mut self.batch);
        // At most four 1 MiB jobs. Pieces larger than the target run alone.
        let limit = if piece_len > CHECK_BATCH_BYTES { 1 } else { 4 };
        if self.checks.len() >= limit {
            let checked = self
                .checks
                .join_next()
                .await
                .context("missing verification job")??;
            self.recycle(checked?, out);
        }
        self.checks
            .spawn_blocking(move || Piece::verify_batch(batch));
        Ok(())
    }

    pub(super) async fn complete(
        &mut self,
        piece: Piece,
        l: &Layout,
        out: &mut Vec<u8>,
    ) -> Result<()> {
        self.first_ogg_piece = false;
        if l.size < 8 << 20 || l.piece < MIN_BATCH_PIECE {
            if let Some(result) = piece.verify()? {
                self.verified(result, out);
            }
            return Ok(());
        }
        self.batch.push(piece);
        let now = Instant::now();
        let deadline = *self.deadline.get_or_insert(now + CHECK_DELAY);
        if self.pending == 0
            || self.batch.len() >= (CHECK_BATCH_BYTES / l.piece).max(1)
            || now >= deadline
        {
            self.dispatch(l.piece, out).await?;
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "bench"))]
mod tests;
