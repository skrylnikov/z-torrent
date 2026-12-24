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
/// Dropping it cancels network tasks. Use [Client::close] for a checkpoint.
pub struct Client(Arc<Native>);

/// Configuration for [Client]. DHT and trackers are enabled by default.
#[derive(Default)]
pub struct ClientBuilder(Config);

impl ClientBuilder {
    /// Set the download root. Relative paths resolve against the current directory.
    pub fn download_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.0.root = path.into();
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
        if let Some(dir) = &state {
            ensure!(
                !dir.starts_with(&root) && !root.starts_with(dir),
                "keep session state separate from downloads"
            );
            ensure!(
                !dir.join("session.json").exists(),
                "legacy state requires the rqbit engine"
            );
        }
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
    /// Initial peer endpoints, also used to resolve magnets.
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
        if (udp && self.0.utp.is_none())
            || (!udp && !self.0.tcp)
            || !self.local_addr().ip().is_unspecified()
        {
            status.send_replace(PortMapping::Off);
            return;
        }
        super::ports::run(self.local_addr().port(), udp, status, &self.0.cancel).await
    }

    /// Configure an independent native session.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::default()
    }

    /// Select a directory for subsequent downloads without moving existing files.
    pub fn set_download_dir(&self, path: impl AsRef<Path>) -> Result<()> {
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
        Ok(self.handle(self.0.register(cmd, raw).await?.id))
    }

    /// Read a .torrent file from disk and start a download.
    pub async fn add_file(&self, path: impl AsRef<Path>) -> Result<Torrent> {
        use tokio::io::AsyncReadExt;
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
        Ok(self.handle(self.0.register(cmd, &[]).await?.id))
    }

    /// Cancel transfers, checkpoint persistent state and stop port mapping.
    pub async fn close(self) {
        self.0.cancel.cancel();
        self.0.stop().await;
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

/// Live counters in the same file order as TorrentInfo.
#[derive(Debug, PartialEq, Eq)]
pub struct Activity {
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

impl Torrent {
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
        let enabled = self.session()?.trackers.is_some();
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
                if !matches!(url.scheme(), "http" | "https" | "udp")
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
        Ok(Activity {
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
            port: self.session()?.announce,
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
        let job = self.job()?;
        let layout = &job.store.layout;
        let p = job.progress.lock();
        let (download_bps, upload_bps) = job.meter.rates();
        Ok(Status {
            folder: layout.folder.clone(),
            name: layout.name.clone(),
            total_bytes: layout.size,
            progress_bytes: p.bytes,
            #[cfg(feature = "sqlite")]
            lifetime: job.totals(),
            uploaded_bytes: job.uploaded.load(Ordering::Relaxed),
            received_bytes: job.received.load(Ordering::Relaxed),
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
            paused: p.active.is_none(),
        })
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

    /// Connect to a manually supplied peer.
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
