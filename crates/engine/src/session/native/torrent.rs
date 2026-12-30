use super::*;
mod reuse;
use announce::{TorrentStatsProvider, TrackerCommsStats, TrackerCommsStatsState};
use network::Endpoint;
use scheduler::{Picker, Uploads};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use tokio::sync::Notify;

#[derive(Default)]
pub(super) struct Traffic {
    pub retire: CancellationToken,
    pub waiting: std::sync::atomic::AtomicBool,
    pub incoming: bool,
    pub transport: &'static str,
    pub down: AtomicU64,
    pub up: AtomicU64,
    pub window: AtomicUsize,
    pub pieces: AtomicUsize,
    pub fast: bool,
    pub mse: bool,
}

pub(super) struct Progress {
    pub budget: peer_budget::Budget,
    pub policy: policy::Policy,
    pub labels: Vec<String>,
    pub subfolder: Option<String>,
    pub selected: Option<HashSet<usize>>,
    pub verified: Vec<bool>,
    pub super_seed: Option<Box<super_seed::SuperSeed>>,
    pub bits: Vec<u8>,
    wanted: Vec<bool>,
    pub picker: Picker,
    pub spans: Vec<selection::Span>,
    pub uploads: Uploads,
    left: usize,
    last_event: Option<Instant>,
    pub bytes: usize,
    pub(super) file_progress: Vec<usize>,
    pub active: Option<CancellationToken>,
    pub error: Option<String>,
    pub peers: HashMap<network::Endpoint, Arc<Traffic>>,
}

#[derive(Default)]
pub(super) struct Transport {
    pub attempts: AtomicUsize,
    pub cancelled: AtomicUsize,
    pub failures: AtomicUsize,
    pub successes: AtomicUsize,
    pub elapsed_ms: AtomicU64,
    pub connections: AtomicUsize,
    pub down: AtomicU64,
    pub up: AtomicU64,
    pub meter: events::Meter,
}

impl Transport {
    pub async fn measure<T>(
        &self,
        deadline: Duration,
        attempt: impl Future<Output = Result<T>>,
    ) -> Result<T> {
        struct Pending<'a>(&'a AtomicUsize);
        impl Drop for Pending<'_> {
            fn drop(&mut self) {
                self.0.fetch_add(1, Relaxed);
            }
        }
        let pending = Pending(&self.cancelled);
        self.attempts.fetch_add(1, Relaxed);
        let start = Instant::now();
        let result = timeout(deadline, attempt)
            .await
            .map_err(anyhow::Error::from)
            .and_then(|r| r);
        std::mem::forget(pending);
        if result.is_ok() {
            self.elapsed_ms
                .fetch_add(start.elapsed().as_millis() as u64, Relaxed);
            self.successes.fetch_add(1, Relaxed);
        } else {
            self.failures.fetch_add(1, Relaxed);
        }
        result
    }
}

pub(super) const TRANSPORTS: [&str; 3] = ["tcp", "utp", "webrtc"];

#[derive(Default)]
pub(super) struct Diagnostics {
    pub transports: [Transport; TRANSPORTS.len()],
    pub incoming: AtomicUsize,
    pub outgoing: AtomicUsize,
    pub disconnected_seeds: AtomicUsize,
    pub dial_failures: AtomicUsize,
    pub handshake_failures: AtomicUsize,
    pub interested: AtomicUsize,
    pub requests: AtomicUsize,
    pub rejected: AtomicUsize,
    pub read_errors: AtomicUsize,
}

pub(super) struct Torrent {
    pub diagnostics: Diagnostics,
    pub id: usize,
    pub reused_bytes: usize,
    pub raw: Vec<u8>,
    pub stamps: Option<Mutex<Vec<resume::Stamp>>>,
    pub resume_bits: Option<Vec<Option<bool>>>,
    pub(super) resumed: usize,
    pub(super) checked: usize,
    pub memory: Arc<memory::Memory>,
    pub store: Store,
    pub events: Arc<events::Events>,
    pub meter: events::Meter,
    pub dirty: std::sync::atomic::AtomicBool,
    pub previous: [u64; 2],
    pub received: AtomicU64,
    pub addresses: tokio::sync::watch::Sender<network::Addresses>,
    pub progress: Mutex<Progress>,
    pub changed: Notify,
    pub piece_ready: Notify,
    pub work: Notify,
    pub playback_demands: AtomicUsize,
    pub pex: pex::Swarm,
    pub contested: Notify,
    pub tracker_changed: Notify,
    pub tracker_epoch: tokio::sync::watch::Sender<()>,
    pub tracker_addresses: Mutex<[Option<std::net::IpAddr>; 2]>,
    pub reports: Mutex<HashMap<url::Url, api::TrackerState>>,
    pub candidates: AtomicUsize,
    #[cfg(feature = "bench")]
    pub upload_trace: Option<Mutex<Vec<(usize, usize)>>>,
    pub uploaded: AtomicU64,
    pub removed: CancellationToken,
    pub writes: parking_lot::RwLock<()>,
    pub have: tokio::sync::broadcast::Sender<usize>,
}

impl Progress {
    pub fn pending_read(&self, available: impl Fn(usize) -> bool) -> bool {
        self.picker.reads.iter().rev().cloned().any(|mut range| {
            range.any(|i| {
                self.wanted[i] && !self.verified[i] && !self.picker.in_flight(i) && available(i)
            })
        })
    }

    pub fn suggest(&mut self, i: usize) {
        self.picker.suggest(i);
    }
    pub fn strategy(&self) -> Strategy {
        self.picker.strategy()
    }

    pub fn availability(&mut self, peer: Endpoint, i: usize, added: bool) -> bool {
        self.picker
            .availability(i, added, self.wanted[i] && !self.verified[i]);
        self.super_seed
            .as_mut()
            .is_some_and(|s| s.observe(peer, i, added))
    }

    pub fn finished(&self) -> bool {
        self.left == 0
    }
    pub fn partial_seed(&self, layout: &Layout) -> bool {
        self.finished() && self.bytes > 0 && self.bytes < layout.size
    }
    pub fn select(&mut self, layout: &Layout, selected: Option<HashSet<usize>>) -> Result<()> {
        self.wanted.fill(selected.is_none());
        if let Some(files) = &selected {
            for &i in files {
                let f = layout.files.get(i).context("invalid file index")?;
                if f.length > 0 {
                    self.wanted
                        [f.offset / layout.piece..(f.offset + f.length).div_ceil(layout.piece)]
                        .fill(true);
                }
            }
        }
        self.selected = selected;
        for span in &self.spans {
            self.wanted[span.range()].fill(span.priority.is_some());
        }
        self.picker.priority = self
            .spans
            .iter()
            .copied()
            .filter(|s| s.priority.unwrap_or(0) > 0)
            .collect();
        self.picker
            .priority
            .sort_by_key(|s| std::cmp::Reverse(s.priority));
        self.picker.reset(&self.wanted, &self.verified);
        self.left = self
            .wanted
            .iter()
            .zip(&self.verified)
            .enumerate()
            .filter(|(_, (w, h))| **w && !**h)
            .map(|(i, _)| layout.len(i))
            .sum();
        Ok(())
    }

    fn mark(&mut self, layout: &Layout, i: usize) {
        self.verified[i] = true;
        self.bits[i / 8] |= 128 >> (i % 8);
        self.bytes += layout.len(i);
        if self.wanted[i] {
            self.left -= layout.len(i);
        }
        layout
            .ranges(i * layout.piece, layout.len(i), |file, _, range| {
                self.file_progress[file] += range.len();
                Ok(())
            })
            .expect("valid file ranges");
    }
}

impl Torrent {
    pub fn new(
        id: usize,
        raw: Vec<u8>,
        store: Store,
        peers: Vec<SocketAddr>,
        selected: Option<HashSet<usize>>,
        strategy: Strategy,
        removed: CancellationToken,
    ) -> Result<Self> {
        let l = &store.layout;
        let n = l.count();
        let mut p = Progress {
            budget: peer_budget::Budget::new(None, usize::MAX),
            policy: policy::Policy::default(),
            labels: Vec::new(),
            subfolder: None,
            selected: None,
            verified: vec![false; n],
            super_seed: None,
            bits: vec![0; n.div_ceil(8)],
            wanted: vec![false; n],
            picker: Picker::new(n, strategy),
            spans: Vec::new(),
            uploads: Uploads::default(),
            left: 0,
            last_event: None,
            bytes: 0,
            file_progress: vec![0; l.files.len()],
            active: None,
            error: None,
            peers: HashMap::new(),
        };
        p.select(l, selected)?;
        Ok(Self {
            id,
            reused_bytes: 0,
            raw,
            stamps: None,
            resume_bits: None,
            resumed: 0,
            checked: 0,
            memory: memory::Memory::new(64 << 20, 0),
            store,
            events: Arc::default(),
            meter: events::Meter::default(),
            dirty: true.into(),
            previous: [0, 0],
            received: AtomicU64::new(0),
            addresses: tokio::sync::watch::channel(network::Addresses {
                manual: peers,
                ..Default::default()
            })
            .0,
            progress: Mutex::new(p),
            changed: Notify::new(),
            piece_ready: Notify::new(),
            work: Notify::new(),
            playback_demands: AtomicUsize::new(0),
            pex: pex::Swarm::default(),
            contested: Notify::new(),
            tracker_addresses: Default::default(),
            reports: Default::default(),
            tracker_changed: Notify::new(),
            tracker_epoch: tokio::sync::watch::channel(()).0,
            diagnostics: Default::default(),
            candidates: AtomicUsize::new(0),
            #[cfg(feature = "bench")]
            upload_trace: std::env::var_os("ZT_TRACE_UPLOADS").map(|_| Mutex::default()),
            uploaded: AtomicU64::new(0),
            removed,
            writes: parking_lot::RwLock::new(()),
            // Each verified piece can generate at most one HAVE.
            have: tokio::sync::broadcast::channel(n.clamp(1, 1024)).0,
        })
    }

    pub fn scan(&mut self, created: bool) -> Result<()> {
        let l = &self.store.layout;
        let mut buf = Vec::new();
        let resume = self.resume_bits.take();
        let p = self.progress.get_mut();
        for i in 0..l.count() {
            ensure!(!self.removed.is_cancelled(), "session closed");
            if let Some(verified) = resume.as_ref().and_then(|r| r[i]) {
                if !verified {
                    continue;
                }
                self.resumed += 1;
            } else if !created {
                self.checked += 1;
                buf.resize(l.len(i), 0);
                let data = buf.as_mut_slice();
                match self.store.read(i * l.piece, data) {
                    Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => continue,
                    Err(e) => return Err(e.into()),
                    Ok(()) if !l.valid(i, data) => continue,
                    Ok(()) => (),
                }
            }
            if p.wanted[i] {
                p.picker.take(i);
            }
            p.mark(l, i);
        }
        Ok(())
    }

    pub fn invalidate_piece(&self, i: usize) -> Result<bool> {
        let l = &self.store.layout;
        ensure!(i < l.count(), "invalid piece index");
        ensure!(!self.store.read_only, "read-only seed");
        let _guard = self.writes.write();
        let mut p = self.progress.lock();
        if !p.verified[i] {
            return Ok(false);
        }
        p.super_seed = None;
        p.verified[i] = false;
        p.bits[i / 8] &= !(128 >> (i % 8));
        p.bytes -= l.len(i);
        l.ranges(i * l.piece, l.len(i), |file, _, range| {
            p.file_progress[file] -= range.len();
            Ok(())
        })?;
        if p.wanted[i] {
            p.left += l.len(i);
            if !p.picker.in_flight(i) {
                p.picker.release(i);
            }
        }
        self.dirty.store(true, Relaxed);
        drop(p);
        self.memory.forget(self.id, Some(i));
        let _ = self.have.send(i);
        self.events
            .push(self.id, "piece_invalidated", json!({"index":i}));
        self.notify_state_change();
        self.work.notify_waiters();
        Ok(true)
    }

    pub fn stats(&self) -> Value {
        let mut value = json!({"id": self.id});
        value["stats"] = self.counters(&self.progress.lock());
        value
    }

    fn counters(&self, p: &Progress) -> Value {
        let l = &self.store.layout;
        let state = if p.error.is_some() {
            "error"
        } else if p.policy.queued {
            "queued"
        } else if p.active.is_none() {
            "paused"
        } else {
            "live"
        };
        let (down, up) = self.meter.rates();
        let received = self.received.load(Relaxed);
        let uploaded = self.uploaded.load(Relaxed);
        let ratio = uploaded as f64
            / if received == 0 {
                l.size as f64
            } else {
                received as f64
            };
        let eta = if p.finished() {
            Some(0)
        } else if down == 0 || p.active.is_none() || p.error.is_some() {
            None
        } else {
            Some((p.left as u64).div_ceil(down))
        };
        json!({"reused_bytes":self.reused_bytes,"resumed_pieces":self.resumed,"checked_pieces":self.checked,"state":state,"finished":p.finished(),"partial_seed":p.partial_seed(l),"super_seed":p.super_seed.is_some(),"error":p.error,"file_progress":p.file_progress,
            "progress_bytes":p.bytes,"total_bytes":l.size,"uploaded_bytes":uploaded,"received_bytes":received,"download_bps":down,"upload_bps":up,
            "ratio":ratio,"eta_seconds":eta,"remaining_bytes":p.left,"num_peers":p.peers.len(),"peer_limit":p.budget.grant,"peer_target":p.budget.target})
    }

    pub fn summary(&self, details: bool) -> Value {
        let l = &self.store.layout;
        let p = self.progress.lock();
        let mut value = json!({"id":self.id,"hash":l.hash.as_string(),"name":l.name,
            "strategy":p.strategy()});
        value["stats"] = self.counters(&p);
        l.describe(&mut value);
        if details {
            #[cfg(feature = "bench")]
            if let Some(trace) = &self.upload_trace {
                value["upload_trace"] = json!(&*trace.lock());
            }
            value["files"] = json!(l.files);
            value["folder"] = json!(l.folder);
            value["only_files"] = json!(p.selected);
            value["piece_length"] = json!(l.piece);
            value["piece_count"] = json!(l.count());
            value["piece_ranges"] = json!(p.spans);
            value["critical"] = json!(p.picker.critical);
            value["read_ahead"] = json!(p.picker.ahead.range().map(|r| [r.start, r.end - 1]));
        }
        value
    }

    pub fn peer_stats(&self) -> Value {
        let p = self.progress.lock();
        let mut peers = serde_json::Map::new();
        for (addr, stats) in &p.peers {
            peers.insert(
                addr.to_string(),
                json!({
                    "state": "live",
                    "conn_kind": stats.transport,
                    "fast": stats.fast,
                    "mse": stats.mse,
                    "request_window": stats.window.load(Relaxed),
                    "counters": {
                        "fetched_bytes": stats.down.load(Relaxed),
                        "uploaded_bytes": stats.up.load(Relaxed)
                    }
                }),
            );
        }
        let addresses = self.addresses.borrow();
        json!({"peers":peers,"manual":addresses.manual,"suppressed":addresses.blocked})
    }

    pub fn notify_state_change(&self) {
        self.changed.notify_waiters();
        self.piece_ready.notify_waiters();
    }

    pub async fn wait(&self, signal: &Notify, ready: impl Fn(&Progress) -> bool) -> Result<()> {
        loop {
            let changed = signal.notified();
            {
                let p = self.progress.lock();
                ensure!(!self.removed.is_cancelled(), "torrent removed");
                if let Some(e) = &p.error {
                    bail!("{e}");
                }
                if ready(&p) {
                    return Ok(());
                }
            }
            changed.await;
        }
    }

    pub async fn read(&self, file: usize, offset: u64, length: usize) -> Result<Vec<u8>> {
        self.read_with_playback(file, offset, length, None).await
    }

    pub(super) async fn read_with_playback(
        &self,
        file: usize,
        offset: u64,
        length: usize,
        media: Option<&mut api::Playback>,
    ) -> Result<Vec<u8>> {
        ensure!(length <= 8 << 20, "read exceeds 8 MiB");
        let l = &self.store.layout;
        let f = l.files.get(file).context("invalid file index")?;
        let offset = usize::try_from(offset)?;
        ensure!(offset <= f.length, "offset past end of file");
        let len = length.min(f.length - offset);
        if len == 0 {
            return Ok(Vec::new());
        }
        let start = f.offset + offset;
        self.await_range(file, start, len, media.is_some(), media, None)
            .await?;
        let mut buf = vec![0; len];
        self.memory.read(self, start, &mut buf)?;
        Ok(buf)
    }

    pub fn selected(&self, file: usize, span: &Range<usize>) -> bool {
        let p = self.progress.lock();
        let base = p.selected.as_ref().is_none_or(|s| s.contains(&file));
        if p.spans.is_empty() || span.is_empty() {
            return base;
        }
        let l = &self.store.layout;
        let offset = l.files[file].offset;
        let range = (offset + span.start) / l.piece..(offset + span.end).div_ceil(l.piece);
        if base {
            return p.wanted[range].iter().all(|w| *w);
        }
        let mut next = range.start;
        for s in &p.spans {
            if s.start > next {
                break;
            }
            if s.end >= next && s.priority.is_some() {
                next = s.end + 1;
            }
        }
        next >= range.end
    }

    pub async fn await_range(
        &self,
        file: usize,
        start: usize,
        len: usize,
        streaming: bool,
        mut media: Option<&mut api::Playback>,
        mut probe: Option<Range<usize>>,
    ) -> Result<()> {
        let l = &self.store.layout;
        let first = start / l.piece;
        let last = (start + len).div_ceil(l.piece);
        let mut refill: Option<(Range<usize>, Instant)> = None;
        let mut priority: Option<ReadPriority<'_>> = None;
        loop {
            let ready = self.piece_ready.notified();
            {
                let mut p = self.progress.lock();
                ensure!(!self.removed.is_cancelled(), "torrent removed");
                ensure!(
                    p.wanted[first..last].iter().all(|v| *v),
                    "file is not selected"
                );
                if let Some(e) = &p.error {
                    bail!("{e}");
                }
                let complete = p.verified[first..last].iter().all(|v| *v);
                // Artwork or a file preview must not displace a playing track.
                let update_window = media.is_some() || p.picker.ahead.media_rate().is_none();
                let latest = update_window
                    && priority
                        .as_ref()
                        .is_none_or(|guard| guard.cancel_ahead == Some(p.picker.ahead.generation));
                let holding = complete
                    && latest
                    && p.active.is_some()
                    && refill.as_ref().is_some_and(|(span, until)| {
                        Instant::now() < *until
                            && p.wanted[span.clone()].iter().all(|&v| v)
                            && !p.verified[span.clone()].iter().all(|&v| v)
                            && p.picker
                                .ahead
                                .rate()
                                .is_some_and(|rate| self.meter.rates().0 < u64::from(rate))
                    });
                if complete && !holding {
                    let playback = media.as_ref().map(|r| r.rate).or(p
                        .picker
                        .ahead
                        .playback_bps
                        .filter(|_| p.picker.ahead.limit > 0));
                    if let Some(guard) = &mut priority {
                        guard.cancel_ahead = None;
                    }
                    if latest && (priority.is_none() || playback.is_some()) {
                        // Start the playback clock when the data becomes usable.
                        p.picker
                            .ahead
                            .observe(l, file, start, len, media.as_deref_mut(), None);
                        if p.picker.ahead.refill_ms() > 0 && !p.picker.reads.is_empty() {
                            self.piece_ready.notify_waiters();
                        }
                    }
                    if latest && let Some(rate) = playback {
                        let down = self.meter.rates().0;
                        p.picker.constrained =
                            (down > 0 && down < u64::from(rate)).then_some((down, p.peers.len()));
                        drop(p);
                        drop(priority);
                        self.work.notify_waiters();
                    }
                    return Ok(());
                }
                ensure!(!streaming || p.active.is_some(), "torrent paused");
                if priority.is_none() {
                    let sequential = update_window
                        && start > l.files[file].offset
                        && p.picker.ahead.sequential(start);
                    if p.picker.ahead.refill_ms() > 0 && !p.picker.reads.is_empty() {
                        self.piece_ready.notify_waiters();
                    }
                    p.picker.reads.push(first..last);
                    if update_window {
                        p.picker.ahead.observe(
                            l,
                            file,
                            start,
                            len,
                            media.as_deref_mut(),
                            probe.take(),
                        );
                        if !sequential && p.picker.ahead.playback_bps.is_none() {
                            p.picker.constrained = None;
                        }
                    }
                    if media.is_some() && !complete {
                        p.picker.ahead.wait_for_media();
                        self.playback_demands.fetch_add(1, Relaxed);
                    }
                    if sequential && let Some((down, _)) = p.picker.constrained {
                        refill = p.picker.ahead.refill(down.max(self.meter.rates().0));
                    }
                    priority = Some(ReadPriority {
                        torrent: self,
                        range: first..last,
                        cancel_ahead: update_window.then_some(p.picker.ahead.generation),
                    });
                    self.work.notify_waiters();
                }
            }
            if let Some((_, until)) = &refill {
                if tokio::time::timeout_at((*until).into(), ready)
                    .await
                    .is_err()
                {
                    refill = None;
                }
            } else {
                ready.await;
            }
        }
    }

    pub fn reserve_from(
        self: &Arc<Self>,
        p: &mut Progress,
        addr: Endpoint,
        delivery: Option<scheduler::Delivery>,
        available: impl Fn(usize) -> bool,
        retry: &mut Option<Retry>,
    ) -> Option<Lease> {
        if p.finished() || p.error.is_some() {
            return None;
        }
        let last_free = p.picker.free == 1;
        let mut deadline = None;
        let picked = p.picker.pick(
            addr,
            delivery.filter(|_| p.peers.len() > 2 || p.picker.ahead.rate().is_some()),
            &p.wanted,
            &p.verified,
            available,
            &mut deadline,
        );
        *retry = deadline.map(Retry::At);
        let (i, next_prefetch) = picked?;
        let Some(buffer) = self.memory.acquire(self.store.layout.len(i)) else {
            p.picker.finish(i, addr, true);
            *retry = Some(Retry::Buffer(self.store.layout.len(i)));
            return None;
        };
        if let Some(next) = next_prefetch {
            p.picker.ahead.prefetch_started(next);
        }
        if last_free && p.picker.free == 0 && p.peers.len() > 1 {
            self.work.notify_waiters();
        }
        Some(Lease {
            buffer: Some(buffer),
            torrent: self.clone(),
            i,
            addr,
            last_report: Instant::now(),
            reported_progress: false,
        })
    }

    pub async fn rotate_uploads(&self, slots: usize) {
        loop {
            self.contested.notified().await;
            while self.progress.lock().uploads.congested(slots) {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let mut p = self.progress.lock();
                if p.uploads.congested(slots) {
                    let seed = p.finished();
                    p.uploads.rotate(slots, seed);
                }
            }
        }
    }
}

// A timed out ABI call or disconnected HTTP reader also drops its priority.
struct ReadPriority<'a> {
    torrent: &'a Torrent,
    range: Range<usize>,
    cancel_ahead: Option<u64>,
}
impl Drop for ReadPriority<'_> {
    fn drop(&mut self) {
        let mut p = self.torrent.progress.lock();
        if self.cancel_ahead == Some(p.picker.ahead.generation) {
            p.picker.ahead.clear();
            p.picker.constrained = None;
        }
        if let Some(i) = p.picker.reads.iter().position(|r| r == &self.range) {
            p.picker.reads.remove(i);
        }
    }
}

// Reservations are owned by the connection or its verification job. Dropping
// either returns unverified work on disconnect, timeout, choke or bad data.
pub(super) enum Retry {
    At(Instant),
    Buffer(usize),
}

impl Retry {
    pub async fn wait(&self, memory: &memory::Memory) {
        match self {
            Self::At(at) => tokio::time::sleep_until((*at).into()).await,
            Self::Buffer(size) => memory.wait_for(*size).await,
        }
    }
}

pub(super) struct Lease {
    pub buffer: Option<memory::PieceBuffer>,
    torrent: Arc<Torrent>,
    pub i: usize,
    addr: Endpoint,
    last_report: Instant,
    pub reported_progress: bool,
}

impl Lease {
    pub fn progressed(&mut self, now: Instant) {
        if now.duration_since(self.last_report) >= Duration::from_millis(100) {
            self.torrent.progress.lock().picker.progressed(self.i);
            self.last_report = now;
            self.reported_progress = true;
        }
    }

    #[cfg(feature = "bench")]
    pub fn owner(&self) -> &Arc<Torrent> {
        &self.torrent
    }

    pub fn valid(&self, data: &[u8]) -> bool {
        self.torrent.store.layout.valid(self.i, data)
    }

    pub fn commit(self, data: &[u8]) -> Result<bool> {
        ensure!(self.valid(data), "piece hash mismatch");
        self.write_verified(data)
    }

    pub fn write_verified(&self, data: &[u8]) -> Result<bool> {
        let range = self.i..self.i + 1;
        if !self.torrent.progress.lock().picker.claim(range.clone()) {
            return Ok(false);
        }
        self.torrent
            .publish(range, |store, at| store.write(at, data))?;
        Ok(true)
    }

    #[cfg(feature = "bench")]
    pub fn commit_run(&self, data: &mut [std::io::IoSlice<'_>]) -> Result<()> {
        let l = &self.torrent.store.layout;
        let valid = data
            .iter()
            .enumerate()
            .take_while(|(n, buf)| l.valid(self.i + n, buf))
            .count();
        ensure!(valid != 0, "piece hash mismatch");
        let indices = self.i..self.i + valid;
        if matches!(
            self.torrent.store.writer,
            storage::BenchWriter::Prehash | storage::BenchWriter::Adaptive(_)
        ) {
            if valid > 1 {
                prehash::record(data[..valid].iter().map(|b| b.len()).sum());
            }
        } else if self.torrent.progress.lock().picker.claim(indices.clone()) {
            self.torrent
                .publish(indices, |store, at| store.write_run(at, &mut data[..valid]))?;
            ensure!(valid == data.len(), "piece hash mismatch");
            return Ok(());
        }
        for (i, buf) in indices.zip(data.iter()) {
            if self.torrent.progress.lock().picker.claim(i..i + 1) {
                self.torrent
                    .publish(i..i + 1, |store, at| store.write(at, buf))?;
            }
        }
        ensure!(valid == data.len(), "piece hash mismatch");
        Ok(())
    }
}

impl Torrent {
    fn publish(
        &self,
        pieces: std::ops::Range<usize>,
        write: impl FnOnce(&Store, usize) -> std::io::Result<()>,
    ) -> Result<()> {
        let l = &self.store.layout;
        #[cfg(feature = "bench")]
        let start = Instant::now();
        let _writing = self.writes.read();
        if self.removed.is_cancelled() {
            bail!("torrent removed");
        }
        if let Err(e) = write(&self.store, pieces.start * l.piece) {
            self.progress.lock().error = Some(e.to_string());
            self.events
                .push(self.id, "error", json!({"message":e.to_string()}));
            self.notify_state_change();
            return Err(e.into());
        }
        #[cfg(feature = "bench")]
        let written = Instant::now();
        self.record_write(pieces.clone());
        let mut progress = self.progress.lock();
        let was_finished = progress.finished();
        for i in pieces.clone() {
            progress.mark(l, i);
        }
        let finished = progress.finished();
        // HAVE wakes idle peers at completion and cancels redundant requests.
        // Only complete Fast peers cannot replace their initial bitfield.
        let broadcast = progress.peers.len() > 1
            && (finished
                || progress.picker.has_backups()
                || progress
                    .peers
                    .values()
                    .any(|peer| !peer.fast || peer.pieces.load(Relaxed) != l.count()));
        if (finished && !was_finished)
            || progress
                .last_event
                .is_none_or(|at| at.elapsed() >= Duration::from_millis(250))
        {
            progress.last_event = Some(Instant::now());
            self.events.push(
                self.id,
                if finished && !was_finished {
                    "done"
                } else {
                    "progress"
                },
                json!({"progress_bytes":progress.bytes,"remaining_bytes":progress.left}),
            );
        }
        drop(progress);
        // Wake peer tasks only after the verified bitfield is visible to them.
        if broadcast {
            for i in pieces {
                let _ = self.have.send(i);
            }
        }
        // A whole-torrent waiter may be blocking on a different OS thread.
        // Range readers still need to see every verified piece immediately.
        self.piece_ready.notify_waiters();
        if finished {
            self.work.notify_waiters();
            self.changed.notify_waiters();
        }
        #[cfg(feature = "bench")]
        profile::record(start, written);
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let t = &self.torrent;
        let mut p = t.progress.lock();
        let missing = !p.verified[self.i] && p.wanted[self.i];
        if p.picker.finish(self.i, self.addr, missing) {
            t.work.notify_waiters();
        }
    }
}

pub(super) struct TrackerStats(pub Arc<Torrent>);
impl TorrentStatsProvider for TrackerStats {
    fn external_ip(&self, ip: std::net::IpAddr) {
        self.0.tracker_addresses.lock()[usize::from(ip.is_ipv6())] = Some(ip);
    }
    fn report(&self, url: &url::Url, success: api::TrackerState) {
        self.0.reports.lock().insert(url.clone(), success);
        self.0.tracker_changed.notify_one();
    }
    fn get(&self) -> TrackerCommsStats {
        let p = self.0.progress.lock();
        TrackerCommsStats {
            partial_seed: p.partial_seed(&self.0.store.layout),
            uploaded_bytes: self.0.uploaded.load(Relaxed),
            downloaded_bytes: p.bytes as u64,
            total_bytes: self.0.store.layout.size as u64,
            torrent_state: TrackerCommsStatsState::Live,
        }
    }
}

#[cfg(feature = "bench")]
mod profile {
    use super::*;

    static PUBLISHES: AtomicU64 = AtomicU64::new(0);
    static WRITE_NS: AtomicU64 = AtomicU64::new(0);
    static NOTIFY_NS: AtomicU64 = AtomicU64::new(0);

    pub(super) fn record(start: Instant, written: Instant) {
        let notify = written.elapsed();
        WRITE_NS.fetch_add((written - start).as_nanos() as u64, Relaxed);
        NOTIFY_NS.fetch_add(notify.as_nanos() as u64, Relaxed);
        PUBLISHES.fetch_add(1, Relaxed);
    }

    #[unsafe(no_mangle)]
    extern "C" fn zt_bench_publishes() -> u64 {
        PUBLISHES.load(Relaxed)
    }

    #[unsafe(no_mangle)]
    extern "C" fn zt_bench_write_ns() -> u64 {
        WRITE_NS.load(Relaxed)
    }

    #[unsafe(no_mangle)]
    extern "C" fn zt_bench_notify_ns() -> u64 {
        NOTIFY_NS.load(Relaxed)
    }
}
