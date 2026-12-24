use super::*;
use crate::meta::{field, int, item};
use bytes::{Buf, BufMut, Bytes, BytesMut};
use mse::Stream;
use std::sync::atomic::Ordering::Relaxed;
use tokio::task::JoinSet;
use torrent::{Lease, Traffic};

// Keep the remote bitfield and the swarm's availability counters in sync,
// including when exchange() is dropped on pause or connection failure.
struct RemotePieces<'a> {
    torrent: &'a Torrent,
    traffic: &'a Traffic,
    bits: Vec<u8>,
    counted: bool,
}

fn piece_count(bits: &[u8], total: usize) -> usize {
    let full = total / 8;
    let tail = total % 8;
    let count: usize = bits[..full].iter().map(|b| b.count_ones() as usize).sum();
    if tail == 0 {
        count
    } else {
        count + (bits[full] >> (8 - tail)).count_ones() as usize
    }
}

impl RemotePieces<'_> {
    fn replace(&mut self, bits: &[u8]) {
        if self.counted {
            let mut p = self.torrent.progress.lock();
            for (byte, (&old, &new)) in self.bits.iter().zip(bits).enumerate() {
                let mut changed = old ^ new;
                while changed != 0 {
                    let offset = changed.leading_zeros() as usize;
                    let i = byte * 8 + offset;
                    if i < self.torrent.store.layout.count() {
                        p.availability(i, new & (128 >> offset) != 0);
                    }
                    changed &= !(128 >> offset);
                }
            }
        }
        self.bits.copy_from_slice(bits);
        self.traffic.pieces.store(
            piece_count(bits, self.torrent.store.layout.count()),
            Relaxed,
        );
    }

    fn have(&mut self, i: usize) {
        let mask = 128 >> (i % 8);
        if self.bits[i / 8] & mask == 0 {
            self.bits[i / 8] |= mask;
            self.traffic.pieces.fetch_add(1, Relaxed);
            if self.counted {
                self.torrent.progress.lock().availability(i, true);
            }
        }
    }
}

impl Drop for RemotePieces<'_> {
    fn drop(&mut self) {
        if self.counted {
            let empty = vec![0; self.bits.len()];
            self.replace(&empty);
        }
    }
}
const CHECK_BATCH_BYTES: usize = 1 << 20;
const MIN_BATCH_PIECE: usize = 64 << 10;
const CHECK_DELAY: Duration = Duration::from_millis(1);
const META_MAX: usize = 8 << 20;
const HEADER: &[u8] = b"\x13BitTorrent protocol";

async fn hello(socket: &mut Stream, hash: Id20, id: Id20, hybrid: bool) -> Result<()> {
    let mut h = [0; 68];
    h[..20].copy_from_slice(HEADER);
    h[25] = 16;
    h[27] = 4;
    if hybrid {
        h[27] |= 16;
    }
    h[28..48].copy_from_slice(&hash.0);
    h[48..].copy_from_slice(&id.0);
    socket.send_in_place(&mut h).await?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Features {
    extended: bool,
    fast: bool,
}

pub(super) async fn handshake(socket: &mut Stream, id: Id20) -> Result<(Id20, Id20, Features)> {
    let mut h = [0; 68];
    socket.read_exact(&mut h).await?;
    ensure!(&h[..20] == HEADER && h[48..] != id.0, "bad handshake");
    Ok((
        Id20::from_bytes(&h[28..48])?,
        Id20::from_bytes(&h[48..])?,
        Features {
            extended: h[25] & 16 != 0,
            fast: h[27] & 4 != 0,
        },
    ))
}

pub(super) async fn connect(
    socket: &mut Stream,
    hash: Id20,
    id: Id20,
    expected: Option<Id20>,
    upgrade: Option<Id20>,
) -> Result<(Id20, Features)> {
    hello(socket, hash, id, upgrade.is_some()).await?;
    let (remote, peer, ext) = handshake(socket, id).await?;
    ensure!(remote == hash || upgrade == Some(remote), "wrong swarm");
    ensure!(expected.is_none_or(|id| id == peer), "wrong peer");
    Ok((remote, ext))
}

fn word(msg: &[u8], start: usize) -> usize {
    u32::from_be_bytes(msg[start..start + 4].try_into().unwrap()) as usize
}

// Keep partial frames across select! cancellation. A single socket read usually
// satisfies several block replies or a whole window of requests.
async fn next(socket: &mut Stream, input: &mut BytesMut, max: usize) -> Result<Bytes> {
    loop {
        if input.len() >= 4 {
            let n = word(input, 0);
            ensure!(n <= max, "oversized frame");
            if input.len() >= 4 + n {
                input.advance(4);
                if n == 0 {
                    continue;
                }
                return Ok(input.split_to(n).freeze());
            }
        }
        input.reserve(64 << 10);
        ensure!(socket.read_buf(input).await? > 0, "peer disconnected");
    }
}

fn extension(out: &mut Vec<u8>, id: u8, dict: &[u8], payload: &[u8]) {
    out.put_u32((2 + dict.len() + payload.len()) as u32);
    out.extend_from_slice(&[20, id]);
    out.extend_from_slice(dict);
    out.extend_from_slice(payload);
}

fn extension_id(dict: &[u8], key: &[u8]) -> Option<u8> {
    u8::try_from(int(field(dict, b"m")?, key)?)
        .ok()
        .filter(|n| *n != 0)
}

async fn fetch_layers(
    socket: &mut Stream,
    input: &mut BytesMut,
    info: &[u8],
) -> Result<v2::Layers> {
    let tree = v2::Tree::parse(info)?;
    let mut layers = v2::Layers::new();
    for (f, hash) in tree.files.iter().zip(&tree.roots) {
        let Some(hash) = hash else { continue };
        if f.length <= tree.piece || layers.contains_key(hash) {
            continue;
        }
        let count = f.length.div_ceil(tree.piece);
        let mut data = Vec::new();
        for index in (0..count).step_by(512) {
            let len = (count - index).clamp(2, 512).next_power_of_two();
            let mut request = Vec::with_capacity(53);
            request.put_u32(49);
            request.push(21);
            request.extend_from_slice(hash);
            request.put_u32((tree.piece / BLOCK).ilog2());
            request.put_u32(index as u32);
            request.put_u32(len as u32);
            request.put_u32(0);
            let expected: [u8; 48] = request[5..].try_into().unwrap();
            socket.send_in_place(&mut request).await?;
            loop {
                let msg = next(socket, input, 512 << 10).await?;
                if !matches!(msg.first(), Some(22 | 23)) {
                    continue;
                }
                ensure!(
                    msg[0] == 22 && msg.len() == 49 + len * 32 && msg[1..49] == expected,
                    "invalid or rejected hash response"
                );
                data.extend_from_slice(&msg[49..49 + 32 * len.min(count - index)]);
                break;
            }
        }
        layers.insert(*hash, data);
    }
    Ok(layers)
}

pub(super) async fn metadata_on(
    mut socket: Stream,
    hash: Id20,
    id: Id20,
    expected: Option<Id20>,
    magnet: &Magnet,
) -> Result<Vec<u8>> {
    let upgrade = magnet.as_id32().map(v2::swarm).filter(|h| *h != hash);
    let (_, features) = connect(&mut socket, hash, id, expected, upgrade).await?;
    ensure!(features.extended, "peer lacks BEP 10");
    let mut input = BytesMut::new();
    let mut out = Vec::new();
    if features.fast {
        out.extend_from_slice(&[0, 0, 0, 1, 15]);
    }
    extension(&mut out, 0, b"d1:md11:ut_metadatai1eee", &[]);
    socket.send_in_place(&mut out).await?;
    let mut info = Vec::new();
    let mut ready = Vec::new();
    let mut remaining = 0;
    loop {
        let msg = next(&mut socket, &mut input, 512 << 10).await?;
        match &msg[..] {
            [20, 0, dict @ ..] if info.is_empty() => {
                let remote = extension_id(dict, b"ut_metadata").context("missing ut_metadata")?;
                let size = int(dict, b"metadata_size").context("missing metadata size")?;
                ensure!((1..=META_MAX).contains(&size), "invalid metadata size");
                info.resize(size, 0);
                remaining = size.div_ceil(BLOCK);
                ready.resize(remaining, false);
                out.clear();
                for i in 0..remaining {
                    extension(
                        &mut out,
                        remote,
                        format!("d8:msg_typei0e5:piecei{i}ee").as_bytes(),
                        &[],
                    );
                }
                socket.send_in_place(&mut out).await?;
            }
            [20, 1, body @ ..] => {
                let mut body = body;
                let dict = item(&mut body, 0).context("invalid metadata reply")?;
                ensure!(int(dict, b"msg_type") == Some(1), "metadata rejected");
                let i = int(dict, b"piece").context("missing metadata index")?;
                ensure!(
                    i < ready.len() && !ready[i] && body.len() == BLOCK.min(info.len() - i * BLOCK),
                    "invalid metadata block"
                );
                info[i * BLOCK..i * BLOCK + body.len()].copy_from_slice(body);
                ready[i] = true;
                remaining -= 1;
                if remaining == 0 {
                    if let Some(v1) = magnet.as_id20() {
                        ensure!(
                            Sha1::digest(&info)[..] == v1.0 && field(&info, b"pieces").is_some(),
                            "v1 metadata hash mismatch"
                        );
                    }
                    if let Some(v2) = magnet.as_id32() {
                        ensure!(
                            sha2::Sha256::digest(&info)[..] == v2.0
                                && int(&info, b"meta version") == Some(2),
                            "v2 metadata hash mismatch"
                        );
                    }
                    if int(&info, b"meta version") == Some(2) {
                        let layers = fetch_layers(&mut socket, &mut input, &info).await?;
                        return Ok(v2::envelope(&info, &magnet.trackers, &layers));
                    }
                    return Ok(storage::envelope(&info, &magnet.trackers));
                }
            }
            _ => (),
        }
    }
}

pub(super) struct Piece {
    lease: Lease,
    data: memory::PieceBuffer,
    requested: usize,
    received: usize,
    blocks: Vec<bool>,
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
    pub(super) fn write_verified(batch: Vec<Self>, start: Instant) -> Result<Verified> {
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

pub(super) type Verified = Vec<usize>;

#[derive(Default)]
struct Pipeline {
    pieces: Vec<Piece>,
    pending: usize,
    window: scheduler::Window,
    retry: Option<torrent::Retry>,
    cancelled: std::collections::VecDeque<(usize, usize, usize)>,
    checks: JoinSet<Result<Verified>>,
    batch: Vec<Piece>,
    deadline: Option<Instant>,
}

impl Pipeline {
    fn request(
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
        let max_pieces = ((2 << 20) / l.piece).clamp(1, 128);
        while self.pending < self.window.target {
            if self
                .pieces
                .last()
                .is_none_or(|p| p.requested == p.blocks.len())
            {
                if self.pieces.len() >= max_pieces {
                    break;
                }
                let mut progress = t.progress.lock();
                if let Some(i) = fast.suggested
                    && fast.available(bits, i, choked)
                {
                    fast.suggested = None;
                    progress.suggest(i);
                }
                let Some(mut lease) = t.reserve_from(
                    &mut progress,
                    addr,
                    |i| fast.available(bits, i, choked),
                    &mut self.retry,
                ) else {
                    break;
                };
                drop(progress);
                let len = l.len(lease.i);
                let data = lease.buffer.take().unwrap();
                self.pieces.push(Piece {
                    lease,
                    data,
                    requested: 0,
                    received: 0,
                    blocks: vec![false; len.div_ceil(BLOCK)],
                });
            }
            let p = self.pieces.last_mut().unwrap();
            if choked && !fast.allowed.contains(&p.lease.i) {
                break;
            }
            let start = p.requested * BLOCK;
            out.put_u32(13);
            out.push(6);
            out.put_u32(p.lease.i as u32);
            out.put_u32(start as u32);
            out.put_u32(BLOCK.min(p.data.len() - start) as u32);
            self.pending += 1;
            p.requested += 1;
        }
        if self.pending == 0 {
            self.window.idle();
        } else {
            self.window.start(Instant::now());
        }
    }

    fn cancel(&mut self, index: usize, out: &mut Vec<u8>) -> bool {
        let Some(pos) = self.pieces.iter().position(|p| p.lease.i == index) else {
            return false;
        };
        let p = self.pieces.remove(pos);
        for b in 0..p.requested {
            if p.blocks[b] {
                continue;
            }
            let start = b * BLOCK;
            let len = BLOCK.min(p.data.len() - start);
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

    fn reject(&mut self, msg: &[u8], out: &mut Vec<u8>) -> Result<bool> {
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
        let block = start / BLOCK;
        ensure!(
            start.is_multiple_of(BLOCK)
                && block < p.requested
                && !p.blocks[block]
                && len == BLOCK.min(p.data.len() - start),
            "invalid reject"
        );
        p.blocks[block] = true;
        self.pending -= 1;
        self.cancel(i, out);
        Ok(true)
    }

    fn accept(&mut self, msg: &[u8]) -> Result<Option<Piece>> {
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
        let block = offset / BLOCK;
        ensure!(
            offset.is_multiple_of(BLOCK)
                && block < p.requested
                && !p.blocks[block]
                && msg.len() - 9 == BLOCK.min(p.data.len() - offset),
            "invalid block"
        );
        p.data[offset..offset + msg.len() - 9].copy_from_slice(&msg[9..]);
        let now = Instant::now();
        p.lease.progressed(now);
        self.window.received(now);
        self.pending -= 1;
        p.received += 1;
        p.blocks[block] = true;
        Ok(if p.received == p.blocks.len() {
            Some(self.pieces.remove(pos))
        } else {
            None
        })
    }

    fn verified(&mut self, i: usize, out: &mut Vec<u8>) {
        out.put_u32(5);
        out.push(4);
        out.put_u32(i as u32);
    }

    fn recycle(&mut self, batch: Verified, out: &mut Vec<u8>) {
        for piece in batch {
            self.verified(piece, out);
        }
    }

    async fn dispatch(&mut self, piece_len: usize, out: &mut Vec<u8>) -> Result<()> {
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

    async fn complete(&mut self, piece: Piece, l: &Layout, out: &mut Vec<u8>) -> Result<()> {
        if l.size < 8 << 20 || !(MIN_BATCH_PIECE..=2 << 20).contains(&l.piece) {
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

struct Inbound<'a>(&'a AtomicUsize);

impl<'a> Inbound<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Relaxed);
        Self(count)
    }
}

impl Drop for Inbound<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

pub(super) struct Connection {
    pub torrent: Arc<Torrent>,
    pub addr: network::Endpoint,
}
impl Drop for Connection {
    fn drop(&mut self) {
        let mut p = self.torrent.progress.lock();
        p.uploads.leave(self.addr);
        if let Some(stats) = p.peers.remove(&self.addr)
            && !matches!(self.addr, network::Endpoint::Web(_))
        {
            let count = self.torrent.store.layout.count();
            if count > 0 && stats.pieces.load(Relaxed) == count {
                self.torrent
                    .diagnostics
                    .disconnected_seeds
                    .fetch_add(1, Relaxed);
            }
            self.torrent.events.push(
                self.torrent.id,
                "peer_disconnected",
                json!({"addr":self.addr.to_string(),"transport":stats.transport}),
            );
        }
        self.torrent.pex.remove(self.addr);
        drop(p);
        self.torrent.work.notify_waiters();
    }
}

pub(super) async fn exchange(
    n: &Native,
    t: Arc<Torrent>,
    mut socket: Stream,
    addr: network::Endpoint,
    link: (Id20, Features),
    outgoing: bool,
) -> Result<()> {
    let (
        swarm,
        Features {
            extended: ext,
            fast,
        },
    ) = link;
    let mut rights = fast::Fast::default();
    let traffic = Arc::new(Traffic {
        transport: socket.transport(),
        incoming: !outgoing && matches!(addr, network::Endpoint::Ip(_)),
        mse: socket.swarm.is_some(),
        fast,
        window: AtomicUsize::new(64),
        ..Default::default()
    });
    let l = &t.store.layout;
    let mut remote_pieces = RemotePieces {
        traffic: &traffic,
        torrent: &t,
        bits: vec![0; l.count().div_ceil(8)],
        counted: t.progress.lock().strategy() == Strategy::Rarest,
    };
    let mut out = Vec::with_capacity(256 << 10);
    let mut interested;
    let mut have = t.have.subscribe();
    {
        let mut p = t.progress.lock();
        ensure!(
            p.peers.len() < n.peer_limit && !p.peers.contains_key(&addr),
            "peer limit"
        );
        p.peers.insert(addr, traffic.clone());
        if outgoing {
            &t.diagnostics.outgoing
        } else {
            &t.diagnostics.incoming
        }
        .fetch_add(1, Relaxed);
        t.events.push(
            t.id,
            "peer_connected",
            json!({"addr":addr.to_string(),"transport":traffic.transport}),
        );
        if fast && (p.bytes == 0 || p.bytes == l.size) {
            out.extend_from_slice(&[0, 0, 0, 1, if p.bytes == 0 { 15 } else { 14 }]);
        } else {
            out.put_u32((p.bits.len() + 1) as u32);
            out.push(5);
            out.extend_from_slice(&p.bits);
        }
        interested = !p.finished();
    }
    let _inbound = match addr {
        network::Endpoint::Ip(remote) if !outgoing && ports::external(remote.ip()) => {
            let index = usize::from(traffic.transport == "utp");
            n.public_incoming.fetch_or(1 << index, Relaxed);
            Some(Inbound::new(&n.live_incoming[index]))
        }
        _ => None,
    };
    let _guard = Connection {
        torrent: t.clone(),
        addr,
    };
    let mut pex = match addr {
        network::Endpoint::Ip(ip) if n.pex && !l.private => Some(pex::Exchange::new(
            &t.pex,
            ip,
            outgoing,
            socket.transport() == "utp",
        )),
        _ => None,
    };
    if !outgoing && matches!(addr, network::Endpoint::Ip(_)) {
        hello(
            &mut socket,
            swarm,
            n.id,
            swarm == l.hash && l.other_swarm().is_some(),
        )
        .await?;
    }
    if ext {
        let extra = if l.private || pex.is_none() {
            ""
        } else {
            "6:ut_pexi2e"
        };
        extension(
            &mut out,
            0,
            format!(
                "d1:md11:ut_metadatai1e{extra}e13:metadata_sizei{}e1:pi{}ee",
                l.info.len(),
                n.announce
            )
            .as_bytes(),
            &[],
        );
    }
    if interested {
        out.extend_from_slice(&[0, 0, 0, 1, 2]);
    }
    let mut input = BytesMut::with_capacity(128 << 10);
    let mut pipe = Pipeline::default();
    let mut remote = None;
    let mut choked = true;
    let mut can_serve = false;
    let mut slot: Option<tokio::sync::watch::Receiver<bool>> = None;
    let mut refill = false;
    let mut upload = 0;
    let mut pex_dirty = false;
    let mut got_field = false;
    let mut grant_pending = fast;
    loop {
        let work = t.work.notified();
        let changed = t.pex.changed.notified();
        if pex_dirty {
            if let Some((id, body)) = pex.as_mut().and_then(|p| p.update(Instant::now())) {
                extension(&mut out, id, &body, &[]);
            }
            pex_dirty = false;
        }
        let pex_enabled = pex.as_ref().is_some_and(pex::Exchange::enabled);
        let next_pex = pex.as_ref().and_then(|p| p.next);
        let allowed = slot.as_mut().is_some_and(|s| *s.borrow_and_update());
        if can_serve != allowed {
            can_serve = allowed;
            out.extend_from_slice(&[0, 0, 0, 1, u8::from(allowed)]);
        }
        // Give an immediately unchoked peer its normal selection order before
        // offering the smaller allowed-fast set for periods of contention.
        if grant_pending && slot.is_some() {
            grant_pending = false;
            rights.grant(&mut out, addr, swarm, l.count());
        }
        if refill && (!choked || !rights.allowed.is_empty()) {
            pipe.request(&t, addr, &remote_pieces.bits, &mut rights, choked, &mut out);
            refill = false;
        }
        // Coalesce requests already in the current read without waiting on the socket.
        let batch_more = upload > 0
            && upload < 256 << 10
            && input.len() >= 17
            && input.starts_with(&[0, 0, 0, 13, 6])
            && n.up.rate().is_none_or(|rate| {
                // Keep limited writes within roughly two milliseconds of payload.
                word(&input, 13) <= (rate.get() as usize / 500).saturating_sub(upload)
            });
        if !out.is_empty() && !batch_more {
            if upload > 0 && n.up.rate().is_some() {
                n.up.charge(upload).await;
            }
            timeout(Duration::from_secs(30), socket.send_in_place(&mut out)).await??;
            out.clear();
            if upload > 0 {
                t.uploaded.fetch_add(upload as u64, Relaxed);
                t.meter.record(0, upload);
                t.events.traffic();
                traffic.up.fetch_add(upload as u64, Relaxed);
                upload = 0;
            }
        }
        if pipe.pending == 0 && pipe.checks.is_empty() && interested && t.progress.lock().finished()
        {
            if outgoing {
                return Ok(());
            }
            interested = false;
            out.extend_from_slice(&[0, 0, 0, 1, 3]);
            continue;
        }
        let idle = pipe.deadline.map_or_else(
            || Duration::from_secs(if pipe.pending > 0 { 30 } else { 120 }),
            |at| at.saturating_duration_since(Instant::now()),
        );
        let max_frame = (remote_pieces.bits.len() + 1).max(64 << 10);
        let msg = tokio::select! {
            biased;
            Some(result) = pipe.checks.join_next(), if !pipe.checks.is_empty() => {
                pipe.recycle(result??, &mut out);
                continue;
            }
            _ = async { slot.as_mut().unwrap().changed().await }, if slot.is_some() => continue,
            _ = async { pipe.retry.as_ref().unwrap().wait(&t.memory).await },
                if pipe.retry.is_some() && pipe.pending == 0 && (!choked || !rights.allowed.is_empty()) => {
                refill = true;
                continue;
            }
            _ = changed, if pex_enabled && next_pex.is_none() => { pex_dirty=true; continue; }
            _ = async { tokio::time::sleep_until(next_pex.unwrap().into()).await }, if pex_enabled && next_pex.is_some() => { pex_dirty=true; continue; }
            result = have.recv() => {
                let i = result.context("peer fell behind local availability")?;
                if pipe.cancel(i, &mut out) {
                    refill = true;
                }
                if remote_pieces.bits[i / 8] & (128 >> (i % 8)) == 0 {
                    out.put_u32(5);
                    out.push(4);
                    out.put_u32(i as u32);
                }
                continue;
            }
            _ = work, if pipe.pending == 0 => {
                if !interested && !t.progress.lock().finished() {
                    out.extend_from_slice(&[0, 0, 0, 1, 2]);
                    interested = true;
                }
                refill = true;
                continue;
            }
            result = timeout(idle, next(&mut socket, &mut input, max_frame)) => match result {
                Err(_) if !pipe.batch.is_empty() => {
                    pipe.dispatch(l.piece, &mut out).await?;
                    continue;
                }
                r => r??,
            },
        };
        match &msg[..] {
            [0] => {
                choked = true;
                if fast {
                    refill = true;
                    continue;
                }
                pipe.pieces.clear();
                pipe.pending = 0;
                pipe.window.idle();
                pipe.retry = None;
            }
            [1] => {
                choked = false;
                rights.rejected.clear();
                refill = true;
            }
            [2] if slot.is_none() => {
                let mut p = t.progress.lock();
                t.diagnostics.interested.fetch_add(1, Relaxed);
                slot = Some(p.uploads.join(addr, traffic.clone(), n.upload_slots));
                if p.uploads.congested(n.upload_slots) {
                    t.contested.notify_one();
                }
            }
            [2] => (),
            [3] => {
                t.progress.lock().uploads.leave(addr);
                slot = None;
            }
            [4, ..] if msg.len() == 5 => {
                let i = word(&msg, 1);
                ensure!(i < l.count(), "invalid HAVE");
                rights.rejected.remove(&i);
                remote_pieces.have(i);
                refill = true;
            }
            [5, rest @ ..] if rest.len() == remote_pieces.bits.len() => {
                ensure!(!fast || !got_field, "duplicate bitfield");
                got_field = true;
                remote_pieces.replace(rest);
                refill = true;
            }
            [14 | 15] if fast => {
                ensure!(!got_field, "duplicate bitfield");
                got_field = true;
                if msg[0] == 14 {
                    let mut all = vec![255; remote_pieces.bits.len()];
                    if !l.count().is_multiple_of(8) {
                        *all.last_mut().unwrap() <<= 8 - l.count() % 8;
                    }
                    remote_pieces.replace(&all);
                }
                refill = true;
            }
            [13 | 17, ..] if fast && msg.len() == 5 => {
                let i = word(&msg, 1);
                ensure!(i < l.count(), "invalid fast piece");
                if msg[0] == 13 {
                    rights.suggested = Some(i);
                } else if rights.allowed.len() < 64 && !rights.allowed.contains(&i) {
                    rights.allowed.push(i);
                }
                refill = true;
            }
            [16, ..] if fast && msg.len() == 13 => {
                if !pipe.reject(&msg, &mut out)? {
                    continue;
                }
                ensure!(rights.rejected.len() < 256, "too many rejected pieces");
                rights.rejected.insert(word(&msg, 1));
                refill = true;
            }
            [13..=17, ..] => bail!("invalid or unnegotiated Fast message"),
            [6, ..] if msg.len() == 13 => {
                let (i, off, len) = (word(&msg, 1), word(&msg, 5), word(&msg, 9));
                ensure!(
                    i < l.count() && (1..=BLOCK).contains(&len) && off + len <= l.wire_len(i),
                    "invalid request"
                );
                t.diagnostics.requests.fetch_add(1, Relaxed);
                if (!can_serve && !rights.granted.contains(&i)) || !t.progress.lock().verified[i] {
                    t.diagnostics.rejected.fetch_add(1, Relaxed);
                    if fast {
                        out.put_u32(13);
                        out.push(16);
                        out.extend_from_slice(&msg[1..]);
                    }
                    continue;
                }
                out.put_u32((len + 9) as u32);
                out.push(7);
                out.extend_from_slice(&msg[1..9]);
                let at = out.len();
                out.resize(at + len, 0);
                let actual = len.min(l.len(i).saturating_sub(off));
                t.memory
                    .read(&t, i * l.piece + off, &mut out[at..at + actual])
                    .inspect_err(|_| {
                        t.diagnostics.read_errors.fetch_add(1, Relaxed);
                    })?;
                upload += len;
            }
            [7, ..] if msg.len() > 9 => {
                if n.down.rate().is_some() {
                    let mut charge = std::pin::pin!(n.down.charge(msg.len() - 9));
                    if pipe.batch.is_empty() {
                        charge.await;
                    } else if futures::poll!(charge.as_mut()).is_pending() {
                        // Verify this burst while the next block waits for its budget.
                        pipe.dispatch(l.piece, &mut out).await?;
                        charge.await;
                    }
                }
                let completed = pipe.accept(&msg)?;
                t.received.fetch_add((msg.len() - 9) as u64, Relaxed);
                t.meter.record(msg.len() - 9, 0);
                t.events.traffic();
                traffic.down.fetch_add((msg.len() - 9) as u64, Relaxed);
                if let Some(piece) = completed {
                    pipe.complete(piece, l, &mut out).await?;
                }
                if traffic.window.load(Relaxed) != pipe.window.target {
                    traffic.window.store(pipe.window.target, Relaxed);
                }
                refill = pipe.pending <= pipe.window.target / 2;
            }
            [21, ..] if msg.len() == 49 => {
                let t = t.clone();
                let request = msg.clone();
                let result = tokio::task::spawn_blocking(move || {
                    v2::response(
                        &t,
                        request[1..33].try_into().unwrap(),
                        word(&request, 33) as u32,
                        word(&request, 37),
                        word(&request, 41),
                        word(&request, 45) as u32,
                    )
                })
                .await?;
                out.put_u32(49 + result.as_ref().map_or(0, |data| data.len() as u32));
                out.push(if result.is_ok() { 22 } else { 23 });
                out.extend_from_slice(&msg[1..]);
                if let Ok(data) = result {
                    out.extend(data);
                }
            }
            [20, 0, dict @ ..] if ext => {
                if field(dict, b"m")
                    .and_then(|m| field(m, b"ut_metadata"))
                    .is_some()
                {
                    remote = extension_id(dict, b"ut_metadata");
                }
                if let Some(p) = &mut pex {
                    p.handshake(dict);
                    pex_dirty = true;
                }
            }
            [20, 1, dict @ ..] if ext => {
                let i = int(dict, b"piece").context("metadata index")?;
                ensure!(
                    int(dict, b"msg_type") == Some(0) && i < l.info.len().div_ceil(BLOCK),
                    "invalid metadata request"
                );
                let dict = format!("d8:msg_typei1e5:piecei{i}e10:total_sizei{}ee", l.info.len());
                extension(
                    &mut out,
                    remote.context("missing extension id")?,
                    dict.as_bytes(),
                    &l.info[i * BLOCK..((i + 1) * BLOCK).min(l.info.len())],
                );
            }
            [20, 2, body @ ..] if ext => {
                if let Some(p) = &mut pex {
                    p.receive(body);
                }
            }
            [0..=7, ..] => bail!("unexpected peer message"),
            _ => (),
        }
    }
}

#[cfg(test)]
mod seed_tests {
    #[test]
    fn seed_count_ignores_padding() {
        assert_eq!(super::piece_count(&[255, 0x80], 9), 9);
        assert_eq!(super::piece_count(&[255, 0x7f], 9), 8);
        assert_eq!(super::piece_count(&[255], 8), 8);
        assert_eq!(super::piece_count(&[], 0), 0);
    }
}

#[cfg(all(test, feature = "bench"))]
mod tests {

    use super::*;

    #[test]
    fn only_verified_runs_are_published_across_gaps_and_files() {
        use storage::BenchWriter::*;
        for mode in [
            Ordinary,
            Prehash,
            Adaptive(Mutex::default()),
            Locked(Mutex::new(())),
            Threaded(writer::Queue::new().unwrap()),
            Grouped,
            Vectored,
        ] {
            check_verified_run(mode);
        }
    }

    const DATA: &[u8] = b"abcdefghijklmnopqrstuv";

    fn test_torrent(mode: storage::BenchWriter) -> Arc<Torrent> {
        let data = DATA;
        let root = std::env::temp_dir();
        let layout = Layout {
            hash: Id20::new([0; 20]),
            name: "test".into(),
            private: true,
            trackers: Vec::new(),
            web_seeds: Vec::new(),
            files: [(0, 13), (13, 0), (13, 9)]
                .into_iter()
                .map(|(offset, length)| storage::Entry {
                    path: format!("zt-writev-{}", rand::random::<u64>()).into(),
                    length,
                    offset,
                })
                .collect(),
            base: root.clone(),
            folder: root.clone(),
            piece: 4,
            size: data.len(),
            v2: None,
            hashes: data.chunks(4).map(|p| Sha1::digest(p).into()).collect(),
            info: Vec::new(),
        };
        let mut store = Store::open(&root, layout, false).unwrap();
        for entry in &store.layout.files {
            std::fs::remove_file(root.join(&entry.path)).unwrap();
        }
        store.writer = mode;
        Arc::new(
            Torrent::new(
                0,
                vec![],
                store,
                vec![],
                None,
                Strategy::Sequential,
                CancellationToken::new(),
            )
            .unwrap(),
        )
    }

    fn piece(t: &Arc<Torrent>, i: usize) -> Piece {
        let data = DATA;
        let mut lease = t
            .reserve_from(
                &mut t.progress.lock(),
                network::Endpoint::Web(0),
                |index| index == i,
                &mut None,
            )
            .unwrap();
        assert_eq!(lease.i, i);
        let mut buf = lease.buffer.take().unwrap();
        buf.copy_from_slice(&data[4 * i..(4 * i + 4).min(data.len())]);
        Piece {
            lease,
            data: buf,
            requested: 1,
            received: 1,
            blocks: vec![true],
        }
    }

    #[test]
    fn adaptive_requires_a_full_contiguous_job_on_a_large_torrent() {
        let t = test_torrent(storage::BenchWriter::Adaptive(Mutex::default()));
        let mut batch = [piece(&t, 0), piece(&t, 1)];
        for p in &mut batch {
            p.data = t.memory.acquire(CHECK_BATCH_BYTES / 2).unwrap();
        }
        let size = prehash::MIN_SIZE;
        assert!(!Piece::eligible(&batch, size - 1));
        assert!(Piece::eligible(&batch, size));
        batch.swap(0, 1);
        assert!(!Piece::eligible(&batch, size));
        batch.swap(0, 1);
        batch[1].data = t.memory.acquire(CHECK_BATCH_BYTES / 2 - 1).unwrap();
        assert!(!Piece::eligible(&batch, size));
        batch[0].data = t.memory.acquire(CHECK_BATCH_BYTES).unwrap();
        assert!(!Piece::eligible(&batch[..1], size));
    }

    #[test]
    fn queued_writes_cannot_publish_after_removal() {
        let t = test_torrent(storage::BenchWriter::Threaded(
            writer::Queue::new().unwrap(),
        ));
        let drain = t.writes.write();
        let batch = vec![piece(&t, 0), piece(&t, 1)];
        let pending = std::thread::spawn(move || Piece::verify_batch(batch));
        t.removed.cancel();
        drop(drain);
        let err = pending.join().unwrap().unwrap_err();
        assert_eq!(err.to_string(), "torrent removed");
        assert_eq!(t.progress.lock().bytes, 0);
        assert!(t.store.read(0, &mut [0]).is_err());
        assert_eq!(Arc::strong_count(&t), 1);
    }

    fn check_verified_run(mode: storage::BenchWriter) {
        let t = test_torrent(mode);
        let piece = |i| piece(&t, i);
        let mut bad = piece(2);
        bad.data[0] ^= 1;
        assert!(Piece::verify_batch(vec![piece(0), piece(1), bad, piece(3)]).is_err());
        assert_eq!(t.progress.lock().bytes, 8);
        let mut one = [0];
        assert!(t.store.read(8, &mut one).is_err());

        Piece::verify_batch(vec![piece(5), piece(2), piece(3), piece(4)]).unwrap();
        assert!(t.progress.lock().finished());
        let mut out = [0; 22];
        t.store.read(0, &mut out).unwrap();
        assert_eq!(&out, DATA);
    }
}
