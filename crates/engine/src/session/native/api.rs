//! Safe handles over the same native engine used by the session ABI.
use super::{Command, Config, Native, Progress, Version, directory, torrent};
use anyhow::{Context, Result, ensure};
use std::{
    net::SocketAddr,
    num::NonZeroU32,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::{Arc, Weak, atomic::Ordering},
};

const MAX_METAINFO: usize = 64 << 20;

/// A BitTorrent session. Keep it alive while using its torrent handles.
/// Dropping it cancels network tasks. Use [Client::shutdown] for a checkpoint.
pub struct Client(Arc<Native>);

/// Configuration for [Client]. DHT and trackers are enabled by default.
#[derive(Default)]
pub struct ClientBuilder(Config);

impl ClientBuilder {
    /// Open newly created seeds for reading only. Allows hard links and prevents payload deletion.
    pub fn read_only_seeds(mut self) -> Self {
        self.0.read_only_seeds = true;
        self
    }

    /// Keep peers choked and never grant allowed-fast requests for file data.
    pub fn download_only(mut self) -> Self {
        self.0.download_only = true;
        self
    }

    /// Set the download root. Relative paths resolve against the current directory.
    pub fn download_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.0.root = path.into();
        self
    }

    /// Maximum concurrent payload downloads. Zero leaves concurrency unrestricted.
    pub fn download_slots(mut self, slots: usize) -> Self {
        self.0.download_slots = Some(slots);
        self
    }

    /// Fix the per-torrent peer ceiling (1–512). The default adapts from 48 to 128.
    pub fn peer_limit(mut self, limit: usize) -> Self {
        self.0.peer_limit = Some(limit);
        self
    }

    /// Set the shared peer budget for this session (default 256).
    pub fn session_peer_limit(mut self, limit: usize) -> Self {
        self.0.session_peer_limit = Some(limit);
        self
    }

    /// Allow restoring downloads in these previously chosen canonical directories.
    pub fn download_roots(mut self, paths: Vec<PathBuf>) -> Self {
        self.0.download_roots = paths;
        self
    }

    /// Enable peer exchange for public torrents.
    pub fn peer_exchange(mut self, enabled: bool) -> Self {
        self.0.ut_pex = Some(enabled);
        self
    }

    /// Bind TCP to this address. Port zero requests an available port.
    pub fn listen(mut self, addr: SocketAddr) -> Self {
        self.0.listen = Some(addr);
        self.0.ipv4_only = Some(addr.is_ipv4());
        self
    }

    /// Enable or disable distributed peer discovery.
    pub fn dht(mut self, enabled: bool) -> Self {
        self.0.dht = Some(enabled);
        self
    }

    /// Supplement the standard DHT bootstrap hosts with known contacts.
    pub fn dht_contacts(mut self, contacts: Vec<SocketAddr>) -> Self {
        if !contacts.is_empty() {
            let mut hosts: Vec<String> = librqbit_dht::DHT_BOOTSTRAP
                .iter()
                .map(|host| host.to_string())
                .collect();
            hosts.extend(contacts.iter().map(ToString::to_string));
            self.0.bootstrap = Some(hosts);
        }
        self
    }

    /// Enable or disable tracker announcements.
    pub fn trackers(mut self, enabled: bool) -> Self {
        self.0.trackers = Some(enabled);
        self
    }

    /// Restrict tracker connections to public addresses, including DNS results.
    pub fn public_trackers_only(mut self) -> Self {
        self.0.public_trackers_only = true;
        self
    }

    /// Enable or disable TCP peer connections.
    pub fn tcp(mut self, enabled: bool) -> Self {
        self.0.tcp = Some(enabled);
        self
    }

    /// Accept plaintext peers and try MSE first on outgoing TCP connections.
    pub fn prefer_tcp_encryption(mut self) -> Self {
        self.0.tcp_encryption = Some(super::Encryption::Preferred);
        self
    }

    /// Require MSE for TCP connections, with no plaintext retry.
    pub fn require_tcp_encryption(mut self) -> Self {
        self.0.tcp_encryption = Some(super::Encryption::Required);
        self
    }

    /// Enable uTP alongside TCP.
    pub fn utp(mut self, enabled: bool) -> Self {
        self.0.utp = Some(enabled);
        self
    }

    /// Enable HTTP Web Seeds for torrents that declare them.
    pub fn web_seeds(mut self, enabled: bool) -> Self {
        self.0.web_seeds = Some(enabled);
        self
    }

    /// Keep downloaded pieces in a bounded RAM store. Incompatible with state_dir.
    pub fn ram_bytes(mut self, bytes: usize) -> Self {
        self.0.ram_bytes = Some(bytes);
        self
    }

    /// Enable WebTorrent signaling with the supplied ICE servers.
    #[cfg(feature = "webrtc")]
    pub fn webrtc(mut self, ice_servers: Vec<String>) -> Self {
        self.0.webrtc = Some(true);
        self.0.ice_servers = Some(ice_servers);
        self
    }

    /// Race WebRTC with IP transports and retry one unanswered offer after three seconds.
    #[cfg(feature = "webrtc")]
    pub fn low_latency(mut self) -> Self {
        self.0.low_latency = true;
        self
    }

    /// Restrict WebRTC sockets to an inclusive UDP port range above 1024.
    #[cfg(feature = "webrtc")]
    pub fn rtc_port_range(mut self, first: u16, last: u16) -> Self {
        self.0.rtc_port_range = Some([first, last]);
        self
    }

    /// Advertise only TURN relay candidates.
    #[cfg(feature = "webrtc")]
    pub fn rtc_relay_only(mut self, enabled: bool) -> Self {
        self.0.rtc_relay_only = enabled;
        self
    }

    /// Bind WebRTC to one local IPv4 interface and use only host candidates.
    /// This mode uses host candidates only. STUN and TURN require the default backend.
    #[cfg(feature = "webrtc")]
    pub fn rtc_host(mut self, host: std::net::Ipv4Addr) -> Self {
        self.0.webrtc = Some(true);
        self.0.rtc_host = Some(host);
        self
    }

    /// Adapt the experimental RTC send queue. Requires a local address set with rtc_host.
    #[cfg(feature = "webrtc")]
    pub fn rtc_adaptive(mut self, enabled: bool) -> Self {
        self.0.rtc_adaptive = enabled;
        self
    }

    /// Restore sessions and save checkpoints outside the download tree.
    pub fn state_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.0.state_dir = Some(path.into());
        self.0.fast_resume = Some(true);
        self
    }

    /// Open on the current Tokio runtime with I/O and time enabled.
    pub async fn build(self) -> Result<Client> {
        self.open(false).await
    }
    #[cfg(feature = "sqlite")]
    /// Open a disk session with a persistent SQLite catalog and traffic counters.
    pub async fn build_sqlite(self) -> Result<Client> {
        self.open(true).await
    }
    async fn open(self, sqlite: bool) -> Result<Client> {
        let cfg = self.0;
        ensure!(!cfg.root.as_os_str().is_empty(), "download_dir is required");
        let root = directory(&std::path::absolute(&cfg.root)?)?;
        let state = cfg
            .state_dir
            .as_ref()
            .map(|p| directory(&std::path::absolute(p)?))
            .transpose()?;
        Ok(Client(Native::open(cfg, root, state, sqlite).await?))
    }
}

/// A magnet URI or the original bencoded .torrent bytes.
pub enum TorrentSource<'a> {
    /// A magnet URI including the magnet prefix.
    Magnet(&'a str),
    /// A complete .torrent file.
    Metainfo(&'a [u8]),
}

impl<'a> From<&'a str> for TorrentSource<'a> {
    fn from(value: &'a str) -> Self {
        Self::Magnet(value)
    }
}

impl<'a> From<&'a [u8]> for TorrentSource<'a> {
    fn from(value: &'a [u8]) -> Self {
        Self::Metainfo(value)
    }
}

/// Per-download settings.
#[derive(Default, Debug, Clone)]
pub struct AddOptions {
    /// Initial peers for magnet lookup and public transfers. Ignored once private metadata is known.
    pub peers: Vec<SocketAddr>,
    /// Start paused after metadata is available.
    pub paused: bool,
    /// Verify and reuse existing files under the download root.
    pub overwrite: bool,
    /// Limit downloads to these zero-based file indices.
    pub only_files: Option<Vec<usize>>,
}

pub use super::ports::PortMapping;

impl Client {
    #[cfg(feature = "sqlite")]
    /// SQLite session totals and last minute of rates, each in download/upload order.
    pub fn statistics(&self) -> ([u64; 2], Vec<[u64; 2]>) {
        self.0.statistics()
    }

    /// Whether a non-local peer initiated a valid handshake over TCP or uTP this session.
    pub fn public_incoming(&self) -> [bool; 2] {
        let flags = self.0.public_incoming.load(Ordering::Relaxed);
        [flags & 1 != 0, flags & 2 != 0]
    }

    /// Current non-local inbound BitTorrent connections, TCP then µTP.
    pub fn live_incoming(&self) -> [usize; 2] {
        self.0
            .live_incoming
            .each_ref()
            .map(|n| n.load(Ordering::Relaxed))
    }

    /// Maintain an IPv4 mapping for the bound peer port until the receiver is dropped.
    pub async fn forward_port(&self, udp: bool, status: tokio::sync::watch::Sender<PortMapping>) {
        if self.0.cancel.is_cancelled()
            || (udp && self.0.utp.is_none())
            || (!udp && !self.0.tcp)
            || !self.local_addr().ip().is_unspecified()
        {
            status.send_replace(PortMapping::Off);
            return;
        }
        let mut network = self.0.recovery.subscribe();
        loop {
            tokio::select! {
                _ = network.changed() => { status.send_replace(PortMapping::Searching); }
                _ = super::ports::run(self.local_addr().port(), udp, status.clone(), &self.0.cancel) => return,
            }
        }
    }

    /// Session-wide restart counts after long pauses and route changes.
    pub fn network_restarts(&self) -> [usize; 2] {
        *self.0.recovery.borrow()
    }

    /// Configure an independent native session.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::default()
    }

    /// Current destination for new downloads.
    pub fn download_directory(&self) -> PathBuf {
        self.0.root.join(&*self.0.download_dir.lock())
    }

    /// Select a directory for subsequent downloads without moving existing files.
    pub fn set_download_dir(&self, path: impl AsRef<Path>) -> Result<()> {
        self.0.ensure_open()?;
        let path = path.as_ref().canonicalize()?;
        ensure!(path.is_dir(), "expected download directory");
        self.0.validate_root(&path)?;
        *self.0.download_dir.lock() = if path == self.0.root {
            PathBuf::new()
        } else {
            path
        };
        Ok(())
    }

    /// Local TCP address after binding.
    pub fn local_addr(&self) -> SocketAddr {
        self.0.listen
    }

    /// Number of IPv4 and IPv6 contacts in the DHT routing tables.
    pub fn dht_nodes(&self) -> Option<usize> {
        let stats = self.0.dht.as_ref()?.stats();
        Some(stats.routing_table_size + stats.routing_table_size_v6)
    }

    /// Set global rates in bytes per second. None removes a limit. Minimum 16 KiB/s.
    pub fn set_limits(
        &self,
        download: Option<NonZeroU32>,
        upload: Option<NonZeroU32>,
    ) -> Result<()> {
        self.0.ensure_open()?;
        self.0.limits(download, upload)?;
        Ok(())
    }

    /// All active and paused torrents, including restored ones.
    pub fn torrents(&self) -> Vec<Torrent> {
        self.0
            .torrents
            .lock()
            .keys()
            .map(|&id| self.handle(id))
            .collect()
    }

    /// Look up a live or paused torrent by its session-local ID.
    pub fn torrent(&self, id: usize) -> Option<Torrent> {
        self.0
            .torrents
            .lock()
            .contains_key(&id)
            .then(|| self.handle(id))
    }

    /// Capture queue membership, then read each job outside the registry lock.
    /// A concurrent removal may still appear in this iteration.
    pub fn queue_snapshot(&self) -> impl ExactSizeIterator<Item = QueueEntry> {
        let jobs: Vec<_> = self.0.torrents.lock().values().cloned().collect();
        jobs.into_iter().map(|job| QueueEntry {
            session_id: job.id,
            hash: job.store.layout.hash,
            candidates: job.candidates.load(Ordering::Relaxed),
            status: job.status(),
        })
    }

    fn handle(&self, id: usize) -> Torrent {
        Torrent {
            id,
            session: Arc::downgrade(&self.0),
        }
    }

    /// Start a download from a magnet URI or a byte slice.
    pub async fn add<'a>(&self, source: impl Into<TorrentSource<'a>>) -> Result<Torrent> {
        self.add_with(source, AddOptions::default()).await
    }

    /// Start a download with explicit peer, selection and storage options.
    pub async fn add_with<'a>(
        &self,
        source: impl Into<TorrentSource<'a>>,
        options: AddOptions,
    ) -> Result<Torrent> {
        self.add_labeled(source, options, Vec::new(), None).await
    }

    /// Set initial labels as part of registration. Existing jobs keep their labels.
    /// An optional single folder name is relative to the configured download directory.
    pub async fn add_labeled<'a>(
        &self,
        source: impl Into<TorrentSource<'a>>,
        options: AddOptions,
        labels: Vec<String>,
        subfolder: Option<String>,
    ) -> Result<Torrent> {
        validate_labels(&labels)?;
        let (magnet, raw) = match source.into() {
            TorrentSource::Magnet(uri) => (Some(uri.to_owned()), &[][..]),
            TorrentSource::Metainfo(raw) => {
                ensure!(
                    !raw.is_empty() && raw.len() <= MAX_METAINFO,
                    "expected 1 byte to 64 MiB of metainfo"
                );
                (None, raw)
            }
        };
        let cmd = Command::Add {
            magnet,
            peers: Some(options.peers),
            only_files: options.only_files,
            paused: Some(options.paused),
            overwrite: Some(options.overwrite),
            strategy: None,
            url_list: None,
        };
        Ok(self.handle(self.0.register(cmd, raw, labels, subfolder).await?.id))
    }

    /// Read a .torrent file from disk and start a download.
    pub async fn add_file(&self, path: impl AsRef<Path>) -> Result<Torrent> {
        use tokio::io::AsyncReadExt;
        self.0.ensure_open()?;
        let file = tokio::fs::File::open(path).await?;
        let mut raw = Vec::new();
        file.take(MAX_METAINFO as u64 + 1)
            .read_to_end(&mut raw)
            .await?;
        self.add(raw.as_slice()).await
    }

    /// Create a v1 torrent from a file or directory under the download root.
    pub async fn seed(&self, path: impl Into<PathBuf>) -> Result<Torrent> {
        self.seed_with(path, Version::V1, Vec::new()).await
    }

    /// Create a torrent with a specific metadata version and tracker URLs.
    pub async fn seed_with(
        &self,
        path: impl Into<PathBuf>,
        version: Version,
        trackers: Vec<String>,
    ) -> Result<Torrent> {
        let cmd = Command::Seed {
            path: path.into(),
            version: Some(version),
            trackers: Some(trackers),
            piece_length: None,
            url_list: None,
        };
        Ok(self.handle(self.0.register(cmd, &[], Vec::new(), None).await?.id))
    }

    /// Register a complete read-only seed. Only pass trusted local checkpoint bytes.
    /// Missing or invalid snapshots force verification before the seed can be announced.
    pub async fn resume_seed(
        &self,
        base: PathBuf,
        metainfo: Vec<u8>,
        snapshot: Vec<u8>,
        paused: bool,
    ) -> Result<Torrent> {
        ensure!(
            matches!(self.0.backend, super::chunks::Backend::Disk),
            "disk storage required"
        );
        ensure!(
            !metainfo.is_empty() && metainfo.len() <= MAX_METAINFO,
            "invalid metainfo length"
        );
        let options = super::Options {
            base,
            paused,
            read_only: true,
            seed_resume: Some(snapshot),
            ..Default::default()
        };
        let job = self.0.add(metainfo, options, true, false, None).await?;
        Ok(self.handle(job.id))
    }

    /// Cancel transfers and save persistent state even when other owners retain the client.
    /// Successful shutdown is idempotent. A failed checkpoint can be retried,
    /// but the session stays closed to new work.
    pub async fn shutdown(&self) -> Result<()> {
        self.0.stop().await
    }

    /// Consume the client and log shutdown errors. Use [Self::shutdown] to handle errors.
    pub async fn close(self) {
        if let Err(e) = self.shutdown().await {
            eprintln!("closing session: {e:#}");
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.0.cancel.cancel();
    }
}

/// A cloneable handle scoped to one client. Dropping it does not remove the torrent.
#[derive(Clone)]
pub struct Torrent {
    id: usize,
    session: Weak<Native>,
}

/// A single file reader. Dropping it releases its current prefetch window.
/// Concurrent readers retain priority for their own pending reads. The latest
/// read on each torrent controls speculative work.
pub struct Playback {
    job: Weak<torrent::Torrent>,
    file: usize,
    pub(super) generation: Option<u64>,
    pub(super) rate: u32,
}

impl Playback {
    /// Read verified bytes with a 10 s near window and up to 60 s of read-ahead.
    /// Supply the estimated media consumption rate in bytes per second.
    pub async fn read(
        &mut self,
        offset: u64,
        length: usize,
        bytes_per_second: u32,
    ) -> Result<Vec<u8>> {
        ensure!(bytes_per_second > 0, "missing playback rate");
        let job = self
            .job
            .upgrade()
            .context("torrent removed or client closed")?;
        self.rate = bytes_per_second;
        tokio::select! {
            _ = job.removed.cancelled() => anyhow::bail!("torrent removed or client closed"),
            result = job.read_with_playback(self.file, offset, length, Some(self)) => result,
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let (Some(job), Some(generation)) = (self.job.upgrade(), self.generation) {
            let mut p = job.progress.lock();
            if p.picker.ahead.generation == generation {
                p.picker.ahead.clear();
                p.picker.constrained = None;
                drop(p);
                job.work.notify_waiters();
            }
        }
    }
}

/// A file entry in torrent order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// Path within the torrent layout.
    pub path: PathBuf,
    /// File size in bytes.
    pub length: usize,
    /// Offset in the torrent payload.
    pub offset: usize,
}

impl torrent::Torrent {
    fn status(&self) -> Status {
        let layout = &self.store.layout;
        let p = self.progress.lock();
        let (download_bps, upload_bps) = self.meter.rates();
        Status {
            folder: layout.folder.clone(),
            name: layout.name.clone(),
            total_bytes: layout.size,
            progress_bytes: p.bytes,
            #[cfg(feature = "sqlite")]
            lifetime: self.totals(),
            uploaded_bytes: self.uploaded.load(Ordering::Relaxed),
            received_bytes: self.received.load(Ordering::Relaxed),
            download_bps,
            upload_bps,
            error: p.error.clone(),
            peers: p.peers.len(),
            seeds: p
                .peers
                .values()
                .filter(|peer| {
                    layout.count() > 0 && peer.pieces.load(Ordering::Relaxed) == layout.count()
                })
                .count(),
            finished: p.finished(),
            queued: p.policy.queued,
            paused: p.active.is_none() && !p.policy.queued,
        }
    }
}

/// A queue row with counters and identity from the same registered torrent.
pub struct QueueEntry {
    /// Stable within the current session.
    pub session_id: usize,
    /// Number of candidate peer endpoints.
    pub candidates: usize,
    /// Current transfer state.
    pub status: Status,
    hash: super::Id20,
}

impl QueueEntry {
    /// Hexadecimal swarm identifier, formatted only when requested.
    pub fn info_hash(&self) -> String {
        self.hash.as_string()
    }
}

/// Snapshot of the torrent's transfer counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Directory containing the payload files.
    pub folder: PathBuf,
    /// Torrent name from the metainfo.
    pub name: String,
    /// Full payload size in bytes.
    pub total_bytes: usize,
    /// Verified bytes.
    pub progress_bytes: usize,
    /// Payload bytes sent.
    pub uploaded_bytes: u64,
    #[cfg(feature = "sqlite")]
    /// Lifetime received and sent payload bytes.
    pub lifetime: [u64; 2],
    /// Payload bytes received, including unverified blocks.
    pub received_bytes: u64,
    /// Recent download rate in bytes per second.
    pub download_bps: u64,
    /// Recent upload rate in bytes per second.
    pub upload_bps: u64,
    /// Last transfer failure, if any.
    pub error: Option<String>,
    /// Connected peers.
    pub peers: usize,
    /// Connected BitTorrent peers advertising every piece, included in peers.
    pub seeds: usize,
    /// All selected pieces have been verified.
    pub finished: bool,
    /// Transfer is waiting for a download slot.
    pub queued: bool,
    /// Transfer is paused.
    pub paused: bool,
}

/// Immutable metadata for a torrent inspector.
#[derive(Debug, PartialEq, Eq)]
pub struct TorrentInfo {
    pub version: Version,
    pub hash: String,
    pub private: bool,
    pub piece_size: usize,
    pub pieces: usize,
    pub trackers: Vec<String>,
    pub files: Vec<FileInfo>,
}

/// Current counters for one connected peer.
#[derive(Debug, PartialEq, Eq)]
pub struct Connection {
    pub endpoint: String,
    pub incoming: bool,
    pub transport: &'static str,
    pub pieces: usize,
    pub downloaded: u64,
    pub uploaded: u64,
    pub mse: bool,
}

/// Safe categories, without tracker URLs, passkeys or server text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackerFailure {
    Timeout,
    Resolve,
    Connect,
    Http(u16),
    Rejected,
    Html,
    InvalidResponse,
    Udp,
}

impl std::fmt::Display for TrackerFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

/// Last announce outcome, in metadata order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackerState {
    Disabled,
    Paused,
    Unsupported,
    Waiting,
    Success,
    Failed(TrackerFailure),
}

/// Per-torrent peer payload totals since registration and rolling bytes per second.
#[derive(Debug, PartialEq, Eq)]
pub struct TransportStats {
    /// Outbound IP attempts or WebRTC handshakes on established data channels.
    pub attempts: usize,
    pub cancelled: usize,
    pub successes: usize,
    pub failures: usize,
    pub average_ms: Option<u64>,
    pub transport: &'static str,
    pub active: usize,
    pub connections: usize,
    pub downloaded: u64,
    pub uploaded: u64,
    pub download_bps: u64,
    pub upload_bps: u64,
}

/// Live counters in the same file order as TorrentInfo.
#[derive(Debug, PartialEq, Eq)]
pub struct Activity {
    pub transports: [TransportStats; 3],
    pub network_restarts: [usize; 2],
    pub demand: usize,
    pub unchoked: usize,
    pub incoming: usize,
    pub outgoing: usize,
    pub disconnected_seeds: usize,
    pub dial_failures: usize,
    pub handshake_failures: usize,
    pub interested: usize,
    pub requests: usize,
    pub rejected: usize,
    pub read_errors: usize,
    pub candidates: usize,
    pub port: u16,
    pub trackers: Vec<TrackerState>,
    pub verified_bytes: Vec<usize>,
    pub connections: Vec<Connection>,
}

fn validate_labels(labels: &[String]) -> Result<()> {
    ensure!(
        labels.len() <= 64
            && labels.iter().all(|label| !label.trim().is_empty()
                && label.len() <= 256
                && !label.chars().any(char::is_control)),
        "invalid torrent labels"
    );
    Ok(())
}

impl Torrent {
    /// Categories persisted alongside the torrent's selection and pause state.
    pub fn labels(&self) -> Result<Vec<String>> {
        Ok(self.job()?.progress.lock().labels.clone())
    }

    /// Replace all labels, rolling back if the session cannot save them.
    pub async fn set_labels(&self, labels: Vec<String>) -> Result<()> {
        validate_labels(&labels)?;
        let session = self.session()?;
        let _guard = session.mutation().await?;
        let job = session.torrent(self.id)?;
        let previous = std::mem::replace(&mut job.progress.lock().labels, labels);
        if let Err(error) = session.save(&job, false) {
            job.progress.lock().labels = previous;
            return Err(error);
        }
        Ok(())
    }

    /// Numeric identifier valid for this session only.
    pub fn session_id(&self) -> usize {
        self.id
    }

    /// Download directory before any multi-file torrent subdirectory.
    pub fn download_directory(&self) -> Result<PathBuf> {
        Ok(self.job()?.store.layout.base.clone())
    }

    /// Number of payload entries without copying the complete file list.
    pub fn file_count(&self) -> Result<usize> {
        Ok(self.job()?.store.layout.files.len())
    }

    /// Return the info hash without copying the file and tracker lists.
    pub fn info_hash(&self) -> Result<String> {
        Ok(self.job()?.store.layout.hash.as_string())
    }

    /// Read static metadata once when opening an inspector.
    pub fn info(&self) -> Result<TorrentInfo> {
        let job = self.job()?;
        let l = &job.store.layout;
        Ok(TorrentInfo {
            version: match (&l.v2, l.hashes.is_empty()) {
                (None, _) => Version::V1,
                (Some(_), true) => Version::V2,
                _ => Version::Hybrid,
            },
            hash: l.hash.as_string(),
            private: l.private,
            piece_size: l.piece,
            pieces: l.count(),
            trackers: l.trackers.clone(),
            files: self.files()?,
        })
    }

    /// Read per-file progress and connected peer traffic.
    pub fn activity(&self) -> Result<Activity> {
        let job = self.job()?;
        let p = job.progress.lock();
        let verified_bytes = p.file_progress.clone();
        let (demand, unchoked) = p.uploads.demand();
        let mut connections: Vec<_> = p
            .peers
            .iter()
            .map(|(addr, t)| Connection {
                endpoint: addr.to_string(),
                incoming: t.incoming,
                transport: t.transport,
                pieces: t.pieces.load(Ordering::Relaxed),
                downloaded: t.down.load(Ordering::Relaxed),
                uploaded: t.up.load(Ordering::Relaxed),
                mse: t.mse,
            })
            .collect();
        drop(p);
        connections.sort_by(|a, b| a.endpoint.cmp(&b.endpoint));
        let session = self.session()?;
        let enabled = session.trackers.is_some();
        let paused = job.progress.lock().active.is_none();
        let reports = job.reports.lock();
        let trackers = job
            .store
            .layout
            .trackers
            .iter()
            .map(|value| {
                if !enabled {
                    return TrackerState::Disabled;
                }
                if paused {
                    return TrackerState::Paused;
                }
                let Ok(url) = url::Url::parse(value) else {
                    return TrackerState::Unsupported;
                };
                if matches!(url.scheme(), "ws" | "wss") && session.webrtc_backend().is_none() {
                    return TrackerState::Disabled;
                }
                if !matches!(url.scheme(), "http" | "https" | "udp" | "ws" | "wss")
                    || url.host().is_none()
                    || (url.scheme() == "udp" && url.port().is_none())
                {
                    return TrackerState::Unsupported;
                }
                match reports.get(&url) {
                    Some(state) => *state,
                    None => TrackerState::Waiting,
                }
            })
            .collect();
        let d = &job.diagnostics;
        let transports = std::array::from_fn(|i| {
            let transport = torrent::TRANSPORTS[i];
            let stats = &d.transports[i];
            let (download_bps, upload_bps) = stats.meter.rates();
            let successes = stats.successes.load(Ordering::Relaxed);
            TransportStats {
                cancelled: stats.cancelled.load(Ordering::Relaxed),
                attempts: stats.attempts.load(Ordering::Relaxed),
                failures: stats.failures.load(Ordering::Relaxed),
                successes,
                average_ms: stats
                    .elapsed_ms
                    .load(Ordering::Relaxed)
                    .checked_div(successes as u64),
                transport,
                active: connections
                    .iter()
                    .filter(|c| c.transport == transport)
                    .count(),
                connections: stats.connections.load(Ordering::Relaxed),
                downloaded: stats.down.load(Ordering::Relaxed),
                uploaded: stats.up.load(Ordering::Relaxed),
                download_bps,
                upload_bps,
            }
        });
        Ok(Activity {
            transports,
            network_restarts: *session.recovery.borrow(),
            demand,
            unchoked,
            incoming: d.incoming.load(Ordering::Relaxed),
            outgoing: d.outgoing.load(Ordering::Relaxed),
            disconnected_seeds: d.disconnected_seeds.load(Ordering::Relaxed),
            dial_failures: d.dial_failures.load(Ordering::Relaxed),
            handshake_failures: d.handshake_failures.load(Ordering::Relaxed),
            interested: d.interested.load(Ordering::Relaxed),
            requests: d.requests.load(Ordering::Relaxed),
            rejected: d.rejected.load(Ordering::Relaxed),
            read_errors: d.read_errors.load(Ordering::Relaxed),
            candidates: job.candidates.load(Ordering::Relaxed),
            port: session.announce,
            trackers,
            verified_bytes,
            connections,
        })
    }

    fn session(&self) -> Result<Arc<Native>> {
        self.session
            .upgrade()
            .filter(|s| !s.cancel.is_cancelled())
            .context("client closed")
    }

    fn job(&self) -> Result<Arc<torrent::Torrent>> {
        self.session()?.torrent(self.id)
    }

    /// Read current progress without a JSON round trip.
    pub fn status(&self) -> Result<Status> {
        Ok(self.job()?.status())
    }

    /// Number of candidate endpoints in the current peer discovery queue.
    pub fn peer_candidates(&self) -> Result<usize> {
        Ok(self.job()?.candidates.load(Ordering::Relaxed))
    }

    /// List files in the same order used by read and select_files.
    pub fn files(&self) -> Result<Vec<FileInfo>> {
        Ok(self
            .job()?
            .store
            .layout
            .files
            .iter()
            .map(|f| FileInfo {
                path: f.path.clone(),
                length: f.length,
                offset: f.offset,
            })
            .collect())
    }

    /// Return the original bencoded metadata.
    pub fn metainfo(&self) -> Result<Vec<u8>> {
        Ok(self.job()?.raw.clone())
    }

    /// Private resume state and the number of pieces restored and checked at registration.
    pub fn seed_checkpoint(&self) -> Result<(Vec<u8>, usize, usize)> {
        let job = self.job()?;
        Ok((job.snapshot()?, job.resumed, job.checked))
    }

    /// Return the magnet URI for sharing.
    pub fn magnet(&self) -> Result<String> {
        self.job()?.store.layout.magnet()
    }

    /// Wait for all selected pieces. Use tokio::time::timeout to bound the wait.
    pub async fn wait(&self) -> Result<()> {
        let job = self.job()?;
        tokio::select! {
            biased;
            _ = job.removed.cancelled() => anyhow::bail!("torrent removed or client closed"),
            result = job.wait(&job.changed, Progress::finished) => result,
        }
    }

    /// Create a playback reader without changing selection or resuming a paused torrent.
    pub fn playback(&self, file: usize) -> Result<Playback> {
        let job = self.job()?;
        ensure!(file < job.store.layout.files.len(), "invalid file index");
        Ok(Playback {
            job: Arc::downgrade(&job),
            file,
            generation: None,
            rate: 0,
        })
    }

    /// Read up to 8 MiB from a zero-based file index, waiting for verified data.
    pub async fn read(&self, file: usize, offset: u64, length: usize) -> Result<Vec<u8>> {
        let job = self.job()?;
        tokio::select! {
            biased;
            _ = job.removed.cancelled() => anyhow::bail!("torrent removed or client closed"),
            result = job.read(file, offset, length) => result,
        }
    }

    async fn control(&self, cmd: Command) -> Result<()> {
        self.session()?.execute(cmd, &[]).await?;
        Ok(())
    }

    /// Connect to a manually supplied peer on a public torrent.
    pub async fn add_peer(&self, addr: SocketAddr) -> Result<()> {
        self.control(Command::AddPeer { id: self.id, addr }).await
    }

    /// Disconnect and exclude this endpoint until it is added again.
    pub async fn remove_peer(&self, addr: SocketAddr) -> Result<()> {
        self.control(Command::RemovePeer { id: self.id, addr })
            .await
    }

    /// Replace the file selection and reset piece overrides.
    pub async fn select_files(&self, files: impl IntoIterator<Item = usize>) -> Result<()> {
        self.control(Command::Select {
            id: self.id,
            files: files.into_iter().collect(),
        })
        .await
    }

    /// Set priority for an inclusive piece range, or deselect it with None.
    pub async fn select_pieces(
        &self,
        range: RangeInclusive<usize>,
        priority: Option<u32>,
    ) -> Result<()> {
        let (start, end) = range.into_inner();
        let id = self.id;
        self.control(match priority {
            Some(_) => Command::SelectPieces {
                id,
                start,
                end,
                priority,
            },
            None => Command::DeselectPieces { id, start, end },
        })
        .await
    }

    /// Pause transfers while keeping the files and metadata.
    pub async fn pause(&self) -> Result<()> {
        self.control(Command::Pause { id: self.id }).await
    }

    /// Resume a paused transfer.
    pub async fn resume(&self) -> Result<()> {
        self.control(Command::Resume { id: self.id }).await
    }

    /// Remove the torrent from this session without deleting its files.
    pub async fn remove(&self) -> Result<()> {
        self.control(Command::Remove { id: self.id }).await
    }
}

pub use super::policy::SeedLimits;

/// Metadata lookup reserved in this session but not yet writing payload files.
pub struct MagnetLookup {
    id: usize,
    hash: String,
    name: String,
    uri: String,
    session: Weak<Native>,
    options: super::Options,
}

/// Resolved metainfo waiting for the caller's final selection and queue settings.
pub struct ResolvedMagnet(MagnetLookup, Vec<u8>);

impl MagnetLookup {
    /// Reserved ID, stable across metadata resolution.
    pub fn session_id(&self) -> usize {
        self.id
    }
    /// Parsed info hash.
    pub fn info_hash(&self) -> &str {
        &self.hash
    }
    /// Display name or hash when no name was supplied.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Download a direct magnet and journal interrupted lookups until completion or timeout.
    #[cfg(feature = "sqlite")]
    pub async fn download(self, deadline: std::time::Duration) -> Result<Torrent> {
        let session = self.session.upgrade().context("session closed")?;
        session.ensure_open()?;
        ensure!(
            self.options.subfolder.is_none(),
            "use resolve for category downloads"
        );
        let hash = self.hash.clone();
        let uri = self.uri.clone();
        if let Some(db) = &session.database {
            db.begin_lookup(&hash, &uri, &session.root.join(&self.options.base))?;
        }
        let result = tokio::time::timeout(deadline, async {
            self.resolve()
                .await?
                .register(false, Vec::new(), SeedLimits::default(), 0)
                .await
        })
        .await;
        if let Some(db) = &session.database
            && !session.cancel.is_cancelled()
        {
            db.end_lookup(&hash, &uri)?;
        }
        result?
    }

    /// Resolve metadata without holding the session mutation lock.
    pub async fn resolve(mut self) -> Result<ResolvedMagnet> {
        let session = self.session.upgrade().context("session closed")?;
        session.ensure_open()?;
        let (raw, peer, files) = session.resolve(&self.uri, &[]).await?;
        self.options.peers = peer.into_iter().collect();
        self.options.selected = files.map(|v| v.into_iter().collect());
        Ok(ResolvedMagnet(self, raw))
    }
}

impl ResolvedMagnet {
    /// Cache these bytes before registration. Registration retains the responding peer.
    pub fn metainfo(&self) -> &[u8] {
        &self.1
    }

    /// Register the resolved torrent using the ID reserved before lookup.
    pub async fn register(
        self,
        paused: bool,
        labels: Vec<String>,
        limits: SeedLimits,
        rank: i64,
    ) -> Result<Torrent> {
        validate_labels(&labels)?;
        limits.validate()?;
        let Self(lookup, raw) = self;
        let session = lookup.session.upgrade().context("session closed")?;
        let mut opts = lookup.options;
        opts.labels = labels;
        opts.paused = paused;
        opts.policy.limits = limits;
        opts.policy.rank = rank;
        let job = session.add(raw, opts, false, false, None).await?;
        Ok(Torrent {
            id: job.id,
            session: lookup.session,
        })
    }
}

impl Client {
    /// Lookups interrupted while downloading to the currently selected directory.
    #[cfg(feature = "sqlite")]
    pub fn interrupted_magnets(&self) -> Result<Vec<MagnetLookup>> {
        let Some(db) = &self.0.database else {
            return Ok(Vec::new());
        };
        let destination = self.download_directory();
        db.pending(&destination)?
            .into_iter()
            .map(|uri| {
                let lookup = self.prepare_magnet(uri, None)?;
                ensure!(
                    self.0.root.join(&lookup.options.base) == destination,
                    "download directory changed"
                );
                Ok(lookup)
            })
            .collect()
    }

    /// Validate external BEP 52 metadata before registration. Only the local
    /// magnet may supply trackers. No URLs or peer hints from the mirror survive.
    pub fn verified_v2_metainfo(uri: &str, raw: &[u8]) -> Result<Vec<u8>> {
        let magnet = super::Magnet::parse(uri)?;
        let expected = magnet.as_id32().context("missing v2 hash")?;
        ensure!(
            magnet.as_id20().is_none() && raw.len() <= MAX_METAINFO,
            "expected v2 magnet"
        );
        let clean = Self::magnet_envelope(raw, &magnet.trackers)?;
        let layout = super::Layout::parse(&clean, Path::new(""))?;
        ensure!(
            layout.v2.is_some_and(|v| v.id == expected) && layout.hashes.is_empty(),
            "unexpected v2 info hash"
        );
        Ok(clean)
    }

    /// Keep only the submitted public tracker URLs, never peer or web seed hints.
    pub fn download_magnet(hash: &str, uri: &str) -> String {
        let hash = percent_encoding::utf8_percent_encode(hash, percent_encoding::NON_ALPHANUMERIC);
        let mut out = url::Url::parse(&format!("magnet:?xt=urn:btih:{hash}")).unwrap();
        if let Ok(input) = url::Url::parse(uri) {
            for (_, value) in input.query_pairs().filter(|(k, _)| k == "tr").take(64) {
                if value.len() > 2048 {
                    continue;
                }
                let Ok(u) = url::Url::parse(&value) else {
                    continue;
                };
                if !u.username().is_empty()
                    || u.password().is_some()
                    || u.fragment().is_some()
                    || !matches!(u.scheme(), "http" | "https" | "udp")
                    || u.port_or_known_default().unwrap_or(0) == 0
                {
                    continue;
                }
                let valid = match u.host() {
                    Some(url::Host::Ipv4(ip)) => super::ports::external(ip.into()),
                    Some(url::Host::Ipv6(ip)) => super::ports::external(ip.into()),
                    Some(url::Host::Domain(name)) => {
                        let name = name.trim_end_matches('.').to_ascii_lowercase();
                        name.contains('.')
                            && !name.ends_with(".localhost")
                            && !name.ends_with(".local")
                            && name.parse().map(super::ports::external).unwrap_or(true)
                    }
                    None => false,
                };
                if valid {
                    out.query_pairs_mut().append_pair("tr", u.as_str());
                }
            }
        }
        out.into()
    }

    fn magnet_envelope(raw: &[u8], trackers: &[String]) -> Result<Vec<u8>> {
        use crate::meta::field;
        let info = field(raw, b"info").context("missing info")?;
        let mut clean = super::storage::envelope(info, trackers);
        if let Some(layers) = field(raw, b"piece layers") {
            clean.pop();
            clean.extend_from_slice(b"12:piece layers");
            clean.extend_from_slice(layers);
            clean.push(b'e');
        }
        Ok(clean)
    }

    /// Validate cached v1 metadata and retain only trackers from the magnet.
    pub fn cached_metainfo(uri: &str, raw: &[u8]) -> Result<Vec<u8>> {
        ensure!(raw.len() <= MAX_METAINFO, "oversized metainfo");
        let magnet = super::Magnet::parse(uri)?;
        let clean = Self::magnet_envelope(raw, &magnet.trackers)?;
        let id = magnet.as_id20().context("missing v1 hash")?;
        ensure!(
            Self::matches_btih(&clean, &id.as_string()),
            "unexpected cached hash"
        );
        Ok(clean)
    }

    /// Validate cached v1 metadata before opening any payload files.
    pub fn matches_btih(raw: &[u8], hash: &str) -> bool {
        super::Layout::parse(raw, Path::new(""))
            .is_ok_and(|layout| !layout.hashes.is_empty() && layout.hash.as_string() == hash)
    }

    /// Count IP peers currently exchanging metadata after a successful handshake.
    pub async fn resolve_metainfo_observed(
        &self,
        uri: &str,
        peers: &[SocketAddr],
        exchanges: &std::sync::atomic::AtomicUsize,
    ) -> Result<(Vec<u8>, Option<SocketAddr>)> {
        self.0.ensure_open()?;
        let (raw, peer, _) = self.0.resolve_observed(uri, peers, exchanges).await?;
        Ok((raw, peer))
    }

    /// Resolve a magnet without registering a transfer. Preserve a responding
    /// IP peer for callers that subsequently add the returned metainfo.
    pub async fn resolve_metainfo(
        &self,
        uri: &str,
        peers: &[SocketAddr],
    ) -> Result<(Vec<u8>, Option<SocketAddr>)> {
        self.0.ensure_open()?;
        let (raw, peer, _) = self.0.resolve(uri, peers).await?;
        Ok((raw, peer))
    }

    /// Validate a magnet, capture the destination and reserve a stable session ID.
    pub fn prepare_magnet(&self, uri: String, subfolder: Option<String>) -> Result<MagnetLookup> {
        self.0.ensure_open()?;
        ensure!(uri.starts_with("magnet:?"), "expected magnet URI");
        let m = super::Magnet::parse(&uri)?;
        let hash = m
            .as_id20()
            .or_else(|| m.as_id32().map(super::v2::swarm))
            .context("missing info hash")?
            .as_string();
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed);
        Ok(MagnetLookup {
            id,
            name: m.name.unwrap_or_else(|| hash.clone()),
            hash,
            uri,
            session: Arc::downgrade(&self.0),
            options: super::Options {
                base: self.0.download_dir.lock().clone(),
                subfolder,
                reserved_id: Some(id),
                ..Default::default()
            },
        })
    }

    /// Maximum concurrent downloads. Zero leaves concurrency unrestricted.
    pub async fn set_download_slots(&self, slots: usize) -> Result<()> {
        let _guard = self.0.mutation().await?;
        self.0.download_slots.store(slots, Ordering::Relaxed);
        self.0.schedule(false)
    }
}

impl Torrent {
    /// Return the seeding limits, active seed seconds, queue rank and waiting state.
    pub fn transfer_policy(&self) -> Result<(SeedLimits, u64, i64, bool)> {
        let t = self.job()?;
        let p = t.progress.lock();
        Ok((
            p.policy.limits,
            p.policy.seeded,
            p.policy.rank,
            p.policy.queued,
        ))
    }

    /// Change the persisted seeding policy and download queue order.
    pub async fn set_transfer_policy(&self, limits: SeedLimits, rank: i64) -> Result<()> {
        limits.validate()?;
        let session = self.session()?;
        let _guard = session.mutation().await?;
        let t = session.torrent(self.id)?;
        let old = {
            let mut p = t.progress.lock();
            let old = p.policy.clone();
            p.policy.limits = limits;
            p.policy.rank = rank;
            old
        };
        if let Err(e) = session.save(&t, false) {
            t.progress.lock().policy = old;
            return Err(e);
        }
        session.schedule(false)
    }

    /// Unregister and unlink the verified payload paths, leaving unrelated files intact.
    pub async fn remove_with_files(&self) -> Result<()> {
        self.session()?.unregister(self.id, true).await
    }
}

/// Resolve a single HTTP byte range into an exclusive span within a file.
pub fn file_byte_range(header: &str, size: usize) -> Option<std::ops::Range<usize>> {
    super::http::range(header, size)
}

#[cfg(all(test, feature = "sqlite"))]
#[tokio::test]
async fn statistics_during_checkpoint() -> Result<()> {
    use std::{
        fs,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    let root = std::env::temp_dir().join(format!("zt-checkpoint-{:032x}", rand::random::<u128>()));
    let client = Client::builder()
        .listen(([127, 0, 0, 1], 0).into())
        .download_dir(root.join("data"))
        .state_dir(root.join("state"))
        .trackers(false)
        .dht(false)
        .build_sqlite()
        .await?;
    fs::write(root.join("data/sample"), b"sample")?;
    let seed = client.seed("sample").await?;
    seed.wait().await?;
    let job = client.0.torrent(seed.session_id())?;
    let expected = client.statistics().0;
    let (ready, (totals, history)) = thread::scope(|scope| -> Result<_> {
        // Simulate an in-flight positional write so snapshot cannot finish.
        let write = job.writes.read();
        job.dirty.store(true, Ordering::Relaxed);
        let flush = scope.spawn(|| client.0.sample(super::database::Sample::Checkpoint));
        let start = Instant::now();
        while job.dirty.load(Ordering::Relaxed) {
            ensure!(
                start.elapsed() < Duration::from_secs(5),
                "checkpoint did not start"
            );
            thread::yield_now();
        }
        let (tx, rx) = mpsc::channel();
        let client = &client;
        let reader = scope.spawn(move || {
            let start = Instant::now();
            let stats = client.statistics();
            tx.send(()).unwrap();
            (stats, start.elapsed())
        });
        let ready = rx.recv_timeout(Duration::from_millis(500)).is_ok();
        drop(write);
        flush.join().unwrap()?;
        let (stats, elapsed) = reader.join().unwrap();
        eprintln!("statistics latency: {elapsed:?}");
        Ok((ready, stats))
    })?;
    drop(job);
    drop(seed);
    client.shutdown().await?;
    let final_stats = client.statistics();
    client.0.sample(super::database::Sample::Checkpoint)?;
    assert_eq!(client.statistics(), final_stats);
    drop(client);
    fs::remove_dir_all(root)?;
    assert!(ready, "statistics waited for the checkpoint");
    assert_eq!(totals, expected);
    assert!(!history.is_empty());
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn playback_follows_seeks_and_only_releases_its_own_window() -> Result<()> {
    use std::{fs, time::Duration};

    let root = std::env::temp_dir().join(format!("zt-playback-{:032x}", rand::random::<u128>()));
    let client = Client::builder()
        .listen(([127, 0, 0, 1], 0).into())
        .download_dir(root.clone())
        .trackers(false)
        .dht(false)
        .build()
        .await?;
    let piece = 256 << 10;
    fs::File::create(root.join("movie"))?.set_len(40 * piece)?;
    let seed = client.seed("movie").await?;
    seed.wait().await?;
    let job = seed.job()?;
    let rate = piece as u32 / 2;
    assert!(seed.playback(1).is_err());
    let mut first = seed.playback(0)?;
    assert!(first.read(0, 1, 0).await.is_err());
    assert_eq!(
        first.read(0, piece as usize, rate).await?.len(),
        piece as usize
    );
    {
        let p = job.progress.lock();
        assert_eq!(p.picker.ahead.near(), Some(1..6));
        assert_eq!(p.picker.ahead.distant(), Some(6..31));
        assert_eq!(p.picker.ahead.refill_ms(), 2000);
        assert_eq!(
            p.picker
                .ahead
                .deadlines(std::time::Instant::now())
                .unwrap()
                .count(),
            5
        );
    }
    let mut seek = seed.playback(0)?;
    seek.read(25 * piece, piece as usize, rate * 2).await?;
    drop(first);
    seed.read(0, 0, 128).await?;
    {
        let p = job.progress.lock();
        assert_eq!(p.picker.ahead.near(), Some(26..36));
        assert_eq!(p.picker.ahead.distant(), Some(36..40));
    }
    drop(seek);
    {
        let p = job.progress.lock();
        assert!(p.picker.ahead.range().is_none());
        assert!(p.picker.ahead.rate().is_none());
        assert_eq!(p.picker.ahead.refill_ms(), 0);
    }
    seed.read(0, 0, piece as usize).await?;
    assert_eq!(job.progress.lock().picker.ahead.range(), Some(1..2));
    let idle = Client::builder()
        .download_dir(root.join("other"))
        .listen(([127, 0, 0, 1], 0).into())
        .dht(false)
        .trackers(false)
        .build()
        .await?;
    let copy = idle.add(seed.metainfo()?.as_slice()).await?;
    let mut reader = copy.playback(0)?;
    assert!(
        tokio::time::timeout(Duration::from_millis(50), reader.read(0, 1, rate))
            .await
            .is_err()
    );
    {
        let copy = copy.job()?;
        let p = copy.progress.lock();
        assert!(p.picker.reads.is_empty());
        assert!(p.picker.ahead.rate().is_none());
    }
    idle.close().await;
    client.close().await;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn network_restart_resumes_active_transfer_and_preserves_pause() -> Result<()> {
    use std::{fs, time::Duration};
    let root = std::env::temp_dir().join(format!("zt-reconnect-{:032x}", rand::random::<u128>()));
    let open = |name| {
        Client::builder()
            .listen(([127, 0, 0, 1], 0).into())
            .download_dir(root.join(name))
            .trackers(false)
            .utp(false)
            .dht(false)
            .build()
    };
    let source = open("source").await?;
    let sink = open("sink").await?;
    let payload = vec![42; 2 << 20];
    fs::write(root.join("source/sample"), &payload)?;
    let seed = source.seed("sample").await?;
    seed.wait().await?;
    sink.0.down.set(NonZeroU32::new(256 << 10));
    let download = sink.add(seed.metainfo()?.as_slice()).await?;
    download.add_peer(source.local_addr()).await?;
    tokio::time::timeout(Duration::from_secs(10), async {
        while download.activity()?.transports[0].downloaded == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    sink.0.reconnect(true);
    sink.0.down.set(None);
    tokio::time::timeout(Duration::from_secs(12), download.wait()).await??;
    let activity = download.activity()?;
    assert_eq!(activity.network_restarts, [1, 0]);
    assert!(activity.transports[0].connections >= 2);
    assert_eq!(
        activity.transports[0].downloaded,
        download.status()?.received_bytes
    );
    assert_eq!(fs::read(root.join("sink/sample"))?, payload);
    download.pause().await?;
    sink.0.reconnect(false);
    assert!(download.status()?.paused);
    assert_eq!(sink.network_restarts(), [1, 1]);
    sink.shutdown().await?;
    source.shutdown().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn stalled_tcp_handshake_loses_to_utp() -> Result<()> {
    tcp_fallback(false).await
}

#[cfg(test)]
#[tokio::test]
async fn stalled_tcp_payload_switches_to_utp() -> Result<()> {
    tcp_fallback(true).await
}

#[cfg(test)]
async fn tcp_fallback(accept_handshake: bool) -> Result<()> {
    use std::{fs, time::Duration};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let root = std::env::temp_dir().join(format!("zt-handshake-{:032x}", rand::random::<u128>()));
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let builder = |name| {
        Client::builder()
            .download_dir(root.join(name))
            .utp(true)
            .dht(false)
            .trackers(false)
    };
    let mut source = builder("source").listen(tcp.local_addr()?);
    source.0.tcp = Some(false);
    let source = source.build().await?;
    let sink = builder("sink")
        .listen(([127, 0, 0, 1], 0).into())
        .build()
        .await?;
    fs::write(root.join("source/sample"), [42; 32768])?;
    let seed = source.seed("sample").await?;
    seed.wait().await?;
    let copy = sink.add(seed.metainfo()?.as_slice()).await?;
    copy.add_peer(source.local_addr()).await?;
    tokio::time::timeout(
        Duration::from_secs(if accept_handshake { 12 } else { 5 }),
        async {
            let (mut stalled, _) = tcp.accept().await?;
            let mut hello = [0; 68];
            stalled.read_exact(&mut hello).await?;
            if accept_handshake {
                hello[48..].fill(42);
                stalled.write_all(&hello).await?;
                stalled.write_all(&[0, 0, 0, 1, 14, 0, 0, 0, 1, 1]).await?;
            }
            let mut messages = Vec::new();
            stalled.read_to_end(&mut messages).await?;
            if accept_handshake {
                assert!(messages.windows(5).any(|msg| msg == [0, 0, 0, 13, 6]));
            }
            copy.wait().await?;
            Ok::<_, anyhow::Error>(())
        },
    )
    .await??;
    let [tcp, utp, _] = copy.activity()?.transports;
    assert_eq!((tcp.attempts, tcp.failures), (1, 0));
    assert_eq!(tcp.cancelled, usize::from(!accept_handshake));
    assert_eq!(tcp.successes, usize::from(accept_handshake));
    assert_eq!(fs::read(root.join("sink/sample"))?, [42; 32768]);
    assert_eq!(utp.successes, 1);
    assert_eq!(utp.downloaded, 32768);
    assert!(utp.average_ms.is_some());
    sink.shutdown().await?;
    source.shutdown().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn tcp_keeps_transferring_while_utp_is_unresponsive() -> Result<()> {
    use std::{fs, time::Duration};
    let root = std::env::temp_dir().join(format!("zt-probe-{:032x}", rand::random::<u128>()));
    let open = |name, utp| {
        Client::builder()
            .listen(([127, 0, 0, 1], 0).into())
            .download_dir(root.join(name))
            .utp(utp)
            .dht(false)
            .trackers(false)
            .build()
    };
    let source = open("source", false).await?;
    let sink = open("sink", true).await?;
    let udp = tokio::net::UdpSocket::bind(source.local_addr()).await?;
    let data = vec![37; 256 << 10];
    fs::write(root.join("source/sample"), &data)?;
    let seed = source.seed("sample").await?;
    seed.wait().await?;
    // Hold the second block until the alternate transport starts dialing.
    source.0.up.set(NonZeroU32::new(512));
    let copy = sink.add(seed.metainfo()?.as_slice()).await?;
    copy.add_peer(source.local_addr()).await?;
    tokio::time::timeout(Duration::from_secs(14), udp.recv(&mut [0; 128])).await??;
    assert_eq!(copy.activity()?.transports[0].active, 1);
    source.0.up.set(None);
    tokio::time::timeout(Duration::from_secs(4), copy.wait()).await??;
    assert_eq!(fs::read(root.join("sink/sample"))?, data);
    let [tcp, utp, _] = copy.activity()?.transports;
    assert_eq!(tcp.connections, 1);
    assert_eq!(utp.attempts, 1);
    assert_eq!(utp.connections, 0);
    sink.shutdown().await?;
    source.shutdown().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}
