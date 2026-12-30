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
    /// Enable local BEP 51 indexing for a SQLite session. Zero (default) disables it.
    #[cfg(feature = "sqlite")]
    pub fn catalog_mib(mut self, mib: u32) -> Self {
        self.0.catalog_mib = mib;
        self
    }

    /// Open newly created seeds for reading only. Allows hard links and prevents payload deletion.
    pub fn read_only_seeds(mut self) -> Self {
        self.0.read_only_seeds = true;
        self
    }

    /// Enable BEP 16 for torrents fully verified at registration. Requires cooperating peers.
    pub fn super_seed(mut self, enabled: bool) -> Self {
        self.0.super_seed = enabled;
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

    /// Bind independent BEP 45 nodes to the given local IPs. An empty list keeps the default socket.
    pub fn dht_bind(mut self, addresses: Vec<std::net::IpAddr>) -> Self {
        self.0.dht_bind = addresses;
        self
    }

    /// Use BEP 43 for discovery without announcing or answering incoming DHT queries.
    pub fn dht_read_only(mut self, enabled: bool) -> Self {
        self.0.dht_read_only = enabled;
        self
    }

    /// Supplement the standard DHT bootstrap hosts with known contacts.
    pub fn dht_contacts(mut self, contacts: Vec<SocketAddr>) -> Self {
        if !contacts.is_empty() {
            let mut hosts: Vec<String> = z_torrent_dht::DHT_BOOTSTRAP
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

    /// Honor BEP 34 DNS TXT preferences on direct, public tracker requests.
    pub fn tracker_dns_preferences(mut self, enabled: bool) -> Self {
        self.0.tracker_dns_preferences = enabled;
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

    /// Shorten initial ACK delays and fill the send window before probing the MTU.
    /// Off by default. Requires uTP to have an effect.
    pub fn utp_fast_start(mut self, enabled: bool) -> Self {
        self.0.utp_fast_start = enabled;
        self
    }

    /// Allow the local uTP sender to switch from CUBIC to BBR after 64 KiB
    /// on loss or sustained RTT inflation. Experimental and off by default.
    pub fn utp_hybrid(mut self, enabled: bool) -> Self {
        self.0.utp_hybrid = enabled;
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

#[cfg(feature = "sqlite")]
pub use super::catalog::{CatalogEntry, CatalogView};
pub use super::ports::PortMapping;
pub use super::scrape::TrackerScrape;
#[cfg(feature = "sqlite")]
pub use super::signing::Publisher;
#[cfg(feature = "sqlite")]
pub use super::subscriptions::Subscription;
pub use super::update::{TorrentUpdate, update_value};
pub use super::{
    feed::{Feed, FeedOptions},
    storage::FileAttributes,
};
pub use z_torrent_dht::item::{
    Item as DhtItem, Signature as DhtSignature, mutable_target, signing_bytes,
};
pub use z_torrent_dht::{DhtSample, DhtScrape, SampleNode};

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

    /// Read a verified BEP 44 item using its target and optional salt.
    pub async fn dht_get(&self, target: [u8; 20], salt: &[u8]) -> Result<Option<DhtItem>> {
        self.0.dht_node()?.get_item(target, salt).await
    }

    /// Publish a BEP 44 item. Returns the number of storage acknowledgements.
    pub async fn dht_put(&self, item: &DhtItem, cas: Option<u64>) -> Result<usize> {
        self.0.publish(item, cas, false).await
    }

    /// Follow signed BEP 50 updates until the last receiver is dropped.
    pub fn subscribe_topic(
        &self,
        initial: DhtItem,
    ) -> Result<tokio::sync::watch::Receiver<DhtItem>> {
        self.0.ensure_open()?;
        self.0
            .dht
            .first()
            .context("DHT disabled")?
            .subscribe_topic(initial)
    }

    /// Check a BEP 46 link without registering or replacing any torrent.
    pub async fn resolve_update(&self, uri: &str) -> Result<TorrentUpdate> {
        self.0.resolve_update(uri).await
    }

    /// Request a BEP 51 sample from one DHT endpoint. The target selects nearby nodes.
    pub async fn dht_sample(
        &self,
        addr: SocketAddr,
        target: Option<[u8; 20]>,
    ) -> Result<Option<DhtSample>> {
        self.0.dht_sample(addr, target).await
    }

    /// Estimate seed and peer counts via BEP 33. None means no usable filters.
    pub async fn dht_scrape(&self, hash: [u8; 20]) -> Result<Option<DhtScrape>> {
        self.0.dht_scrape(super::Id20::new(hash)).await
    }

    /// Request BEP 48 counters for up to 64 swarms, keyed by hexadecimal info hash.
    pub async fn tracker_scrape(
        &self,
        announce: &str,
        hashes: &[[u8; 20]],
    ) -> Result<std::collections::HashMap<String, TrackerScrape>> {
        let hashes: Vec<_> = hashes.iter().copied().map(super::Id20::new).collect();
        self.0.tracker_scrape(announce, &hashes).await
    }

    /// Number of IPv4 and IPv6 contacts in the DHT routing tables.
    pub fn dht_nodes(&self) -> Option<usize> {
        self.0.dht.first()?;
        Some(
            self.0
                .dht
                .iter()
                .map(|d| {
                    let stats = d.stats();
                    stats.routing_table_size + stats.routing_table_size_v6
                })
                .sum(),
        )
    }

    /// Local DHT endpoints in configuration order.
    pub fn dht_addresses(&self) -> Vec<SocketAddr> {
        self.0.dht.iter().map(|d| d.listen_addr()).collect()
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
        self.seed_with_piece_length(
            path,
            version,
            trackers,
            super::registry::DEFAULT_PIECE_LENGTH,
        )
        .await
    }

    /// Create a torrent with a power-of-two piece length from 16 KiB to 16 MiB.
    /// Smaller pieces can shorten the wait for the first verified audio bytes.
    /// Changing the piece length changes the torrent identity.
    pub async fn seed_with_piece_length(
        &self,
        path: impl Into<PathBuf>,
        version: Version,
        trackers: Vec<String>,
        piece_length: u32,
    ) -> Result<Torrent> {
        let cmd = Command::Seed {
            feed: None,
            path: path.into(),
            version: Some(version),
            trackers: Some(trackers),
            piece_length: Some(piece_length),
            url_list: None,
        };
        Ok(self.handle(self.0.register(cmd, &[], Vec::new(), None).await?.id))
    }

    /// Add one explicitly selected torrent from a feed to the download queue.
    pub async fn add_feed_item(&self, id: usize, index: usize) -> Result<Torrent> {
        let torrent = self.0.torrent(id)?;
        let raw = torrent.feed_item(index).await?;
        self.add(raw.as_slice()).await
    }

    /// Seed an ordered BEP 49 catalogue from regular files in a directory under the download root.
    pub async fn seed_feed(
        &self,
        path: impl Into<PathBuf>,
        options: FeedOptions,
        trackers: Vec<String>,
    ) -> Result<Torrent> {
        let cmd = Command::Seed {
            feed: Some(options),
            path: path.into(),
            version: None,
            trackers: Some(trackers),
            piece_length: Some(16384),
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
    pub attributes: FileAttributes,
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
            reused_bytes: self.reused_bytes,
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
            partial_seed: p.partial_seed(layout),
            super_seed: p.super_seed.is_some(),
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
    /// Verified file bytes copied locally when this job was added, excluding padding.
    pub reused_bytes: usize,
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
    /// All selected pieces are present, but part of the torrent is missing.
    pub partial_seed: bool,
    /// BEP 16 initial seeding is active for this torrent.
    pub super_seed: bool,
    /// Transfer is waiting for a download slot.
    pub queued: bool,
    /// Transfer is paused.
    pub paused: bool,
}

/// Immutable metadata for a torrent inspector.
#[derive(Debug, PartialEq, Eq)]
pub struct TorrentInfo {
    pub feed: Option<Feed>,
    #[cfg(feature = "sqlite")]
    pub update_host: Option<String>,
    /// Verified BEP 35 signatures, with digest algorithm and SHA-256 certificate fingerprint.
    #[cfg(feature = "sqlite")]
    pub signatures: Option<Vec<String>>,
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
        #[cfg(feature = "sqlite")]
        let report = super::signing::inspect(&job.raw, None);
        Ok(TorrentInfo {
            feed: l.feed.clone(),
            #[cfg(feature = "sqlite")]
            update_host: super::subscriptions::web::update_url(&job.raw, &report)
                .and_then(|u| u.host_str().map(str::to_owned)),
            #[cfg(feature = "sqlite")]
            signatures: crate::meta::field(&job.raw, b"signatures").map(|_| report.verified),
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
                attributes: f.attributes.clone(),
                path: f.path.clone(),
                length: f.length,
                offset: f.offset,
            })
            .collect())
    }

    /// Validate one selected BEP 49 item as torrent metadata without registering it.
    pub async fn feed_item(&self, file: usize) -> Result<Vec<u8>> {
        self.job()?.feed_item(file).await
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

    /// Withdraw a verified piece without deleting its bytes. Wanted pieces become eligible for download.
    pub async fn invalidate_piece(&self, index: usize) -> Result<()> {
        self.control(Command::InvalidatePiece { id: self.id, index })
            .await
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
    /// Parsed info hash, or the BEP 44 lookup target for an unresolved BEP 46 link.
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
            if session.database.is_some()
                && let Some(source) = super::update::Source::parse(&uri)?
            {
                let id = session
                    .subscribe_magnet(&source, &uri, self.options)
                    .await?;
                return Ok(Torrent {
                    id,
                    session: self.session,
                });
            }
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
    #[cfg(feature = "sqlite")]
    /// Search verified local entries without sending the query to peers.
    pub async fn search_catalog(&self, query: String) -> Result<Vec<CatalogEntry>> {
        let Some(db) = self.0.catalog.clone() else {
            return Ok(Vec::new());
        };
        ensure!(query.len() <= 1024, "catalog query too long");
        tokio::task::spawn_blocking(move || db.search(&query)).await?
    }

    #[cfg(feature = "sqlite")]
    /// Local catalog statistics and up to 50 matching entries, newest first.
    pub async fn catalog_view(&self, query: String) -> Result<CatalogView> {
        let Some(db) = self.0.catalog.clone() else {
            return Ok(CatalogView::default());
        };
        ensure!(query.len() <= 1024, "catalog query too long");
        tokio::task::spawn_blocking(move || db.view(&query)).await?
    }

    #[cfg(feature = "sqlite")]
    /// Subscribe to a public RSS feed. Each transfer needs explicit selection.
    pub async fn subscribe_rss(&self, url: &str) -> Result<()> {
        self.0.subscribe_web(url, None, None).await
    }

    /// Opt in to BEP 39 polling for one torrent.
    #[cfg(feature = "sqlite")]
    pub async fn follow_updates(&self, id: usize) -> Result<()> {
        let job = self.0.torrent(id)?;
        let report = super::signing::inspect(&job.raw, None);
        let url = super::subscriptions::web::update_url(&job.raw, &report)
            .context("no supported update URL")?;
        self.0
            .subscribe_web(
                url.as_str(),
                Some(job.store.layout.hash.as_string()),
                report.publisher.filter(|_| report.strong),
            )
            .await
    }

    #[cfg(feature = "sqlite")]
    pub fn subscriptions(&self) -> Vec<Subscription> {
        self.0.subscriptions.lock().list()
    }
    /// Check, download, change automatic downloads or unsubscribe.
    #[cfg(feature = "sqlite")]
    pub async fn subscription_action(&self, id: &str, action: &str) -> Result<()> {
        self.0.subscription_action(id, action).await
    }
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

    pub(super) fn magnet_envelope(raw: &[u8], trackers: &[String]) -> Result<Vec<u8>> {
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
        let preview;
        let m = if let Some(source) = super::update::Source::parse(&uri)? {
            preview = super::update::Source::pinned(&uri, &hex::encode(source.target()))?;
            super::Magnet::parse(&preview)?
        } else {
            super::Magnet::parse(&uri)?
        };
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
            p.policy.snapshot().seeded,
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
            if t.store.read_only {
                let active = p.active.is_some();
                p.policy.running(active);
            }
            old
        };
        if let Err(e) = session.save(&t, false) {
            t.progress.lock().policy = old;
            return Err(e);
        }
        if t.store.read_only {
            let mut jobs = session.torrents.lock();
            if limits == SeedLimits::default() {
                jobs.scheduled.remove(&t.id);
            } else {
                jobs.scheduled.insert(t.id);
            }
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
async fn audio_seed_piece_length() -> Result<()> {
    let root = std::env::temp_dir().join(format!("zt-audio-{:032x}", rand::random::<u128>()));
    let client = Client::builder()
        .listen(([127, 0, 0, 1], 0).into())
        .download_dir(root.clone())
        .trackers(false)
        .dht(false)
        .build()
        .await?;
    std::fs::write(root.join("track.opus"), vec![1; 300_000])?;
    let seed = client
        .seed_with_piece_length("track.opus", Version::V2, vec![], 64 << 10)
        .await?;
    seed.wait().await?;
    assert_eq!(seed.info()?.piece_size, 64 << 10);
    drop(seed);
    client.shutdown().await?;
    std::fs::remove_dir_all(root)?;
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
#[test]
fn utp_tuning_is_opt_in_for_both_apis() -> Result<()> {
    let defaults: Config = serde_json::from_str(r#"{"root":"."}"#)?;
    assert!(!defaults.utp_fast_start);
    assert!(!defaults.utp_hybrid);
    let hybrid: Config = serde_json::from_str(r#"{"root":".","utp_hybrid":true}"#)?;
    assert!(hybrid.utp_hybrid && !hybrid.utp_fast_start);
    let hybrid = Client::builder().utp_hybrid(true);
    assert!(hybrid.0.utp_hybrid && !hybrid.0.utp_fast_start);
    assert_eq!(hybrid.0.utp, None);
    assert!(!Client::builder().utp(true).0.utp_fast_start);
    let enabled: Config = serde_json::from_str(r#"{"root":".","utp_fast_start":true}"#)?;
    assert!(enabled.utp_fast_start);
    let builder = Client::builder().utp_fast_start(true);
    assert!(builder.0.utp_fast_start && !builder.0.utp_hybrid);
    assert_eq!(builder.0.utp, None);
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

#[cfg(all(test, feature = "sqlite"))]
#[tokio::test]
async fn catalog_reads_metadata_without_adding_a_job() -> Result<()> {
    use std::{fs, time::Duration};
    let root =
        std::env::temp_dir().join(format!("zt-catalog-peer-{:032x}", rand::random::<u128>()));
    let build = |dir| {
        Client::builder()
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .trackers(false)
            .download_dir(root.join(dir))
    };
    let source = build("source").build().await?;
    fs::write(root.join("source/example"), b"sample")?;
    let seed = source.seed("example").await?;
    seed.wait().await?;
    let open = || {
        build("sink")
            .state_dir(root.join("state"))
            .catalog_mib(4)
            .build_sqlite()
    };
    let client = open().await?;
    let hash = seed.info_hash()?.parse()?;
    let magnet = super::Magnet::new(Some(hash), None, vec![], None)?;
    let entry = tokio::time::timeout(
        Duration::from_secs(5),
        client.0.catalog_peer(source.local_addr(), hash, &magnet),
    )
    .await??;
    assert_eq!((entry.size, entry.files), (6, 1));
    client.0.catalog.as_ref().unwrap().insert(entry.clone())?;
    client.shutdown().await?;
    drop(client);
    let restored = open().await?;
    assert_eq!(restored.search_catalog("EXAMPLE".into()).await?, [entry]);
    assert!(restored.torrents().is_empty());
    assert!(!root.join("sink/example").exists());
    restored.shutdown().await?;
    source.shutdown().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(all(test, feature = "sqlite"))]
#[tokio::test]
async fn signed_subscriptions() -> Result<()> {
    use super::{CancellationToken, Dht, Id20, update::Source};
    use sha1::{Digest, Sha1};
    use std::{fs, time::Duration};
    let root = std::env::temp_dir().join(format!("zt-sub-{:032x}", rand::random::<u128>()));
    let cancel = CancellationToken::new();
    let router = Dht::bind(
        None,
        true,
        Some(vec!["127.0.0.1:1".into()]),
        false,
        None,
        cancel.clone(),
    )
    .await?;
    let builder = |dir: &str| {
        let mut b = Client::builder()
            .listen(([127, 0, 0, 1], 0).into())
            .download_dir(root.join(dir))
            .trackers(false);
        b.0.bootstrap = Some(vec![format!("127.0.0.1:{}", router.listen_addr().port())]);
        b
    };
    let open = || {
        builder("downloads")
            .state_dir(root.join("state"))
            .build_sqlite()
    };
    let publisher = builder("seed").build().await?;
    let client = open().await?;
    let key = "faf3e98d96766a39608b11c39abdfccaa6582bc61b4af8e44c317b2acdbd233a";
    let uri = format!("magnet:?xs=urn:btpk:{key}&s=61&dn=Example");
    let source = Source::parse(&uri)?.unwrap();
    let id = hex::encode(source.target());
    let mut versions = Vec::new();
    let signatures = [
        "567ca8535a81ac5309548db46c80f91644c945ef0a0ea2d0afc6ba3c0f48a2658db955e81f387f00ac38662b52ac0eb6eac1b3399e346a6b1c29c0c6b96ecd0f",
        "2478cbefac8388899d761d2aa0edaa583c4f19a7fffe1b6e167415787bbbcfdc3d4702442bf9fed99217c0154efb81a4d9a267e08a2cecfea3d0612a37e12d07",
        "e7e60f726503dbfb7a3758ba8d06d5aec71082efe3e694ca6347a311e9c8fb6cafb496bf3d3aa93c9ab48f79a172de34b25764ca992e14d13594268b82ef2402",
    ];
    for (n, sig) in signatures.iter().enumerate() {
        // All three nodes share the router's per-IP request budget.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let seq = (n + 1) as u64;
        let mut info = b"d6:lengthi1e4:name1:x12:piece lengthi16384e6:pieces20:".to_vec();
        info.extend(Sha1::digest(seq.to_string()));
        info.push(b'e');
        let hash: [u8; 20] = Sha1::digest(&info).into();
        let item = DhtItem::signed(
            update_value(hash),
            DhtSignature {
                key: source.key,
                salt: b"a".to_vec(),
                seq,
                sig: hex::decode(sig)?.try_into().unwrap(),
            },
        )?;
        let raw = [b"d4:info".as_slice(), &info, b"e"].concat();
        let dir = root.join("seed").join(seq.to_string());
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("x"), seq.to_string())?;
        publisher
            .add_labeled(
                raw.as_slice(),
                AddOptions {
                    overwrite: true,
                    ..Default::default()
                },
                vec![],
                Some(seq.to_string()),
            )
            .await?
            .wait()
            .await?;
        versions.push(item);
        let deadline = Duration::from_secs(12);
        tokio::time::timeout(deadline, async {
            use futures::StreamExt;
            loop {
                if tokio::time::timeout(
                    Duration::from_millis(100),
                    client
                        .0
                        .dht
                        .first()
                        .unwrap()
                        .get_peers(Id20::new(hash), None)
                        .next(),
                )
                .await
                .is_ok()
                {
                    break;
                }
            }
        })
        .await
        .context("waiting for seed announcement")?;
        publisher.dht_put(versions.last().unwrap(), None).await?;
        tokio::time::timeout(deadline, async {
            if seq == 1 {
                client
                    .prepare_magnet(uri.clone(), None)?
                    .download(deadline)
                    .await?;
            } else if seq == 2 {
                client.subscription_action(&id, "check").await?;
                assert!(client.subscriptions()[0].pending);
                client.subscription_action(&id, "download").await?;
                client.subscription_action(&id, "auto").await?;
            } else {
                // No manual check. The periodic refresh is much later than this deadline.
                while !client
                    .subscriptions()
                    .iter()
                    .any(|r| r.seq == "3" && !r.busy && !r.pending)
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            for t in client.torrents() {
                t.wait().await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        assert!(!client.subscriptions()[0].pending);
        assert_eq!(
            fs::read_to_string(root.join("downloads").join(hex::encode(hash)).join("x"))?,
            seq.to_string()
        );
    }
    client.shutdown().await?;
    drop(client);
    let restored = open().await?;
    assert_eq!(restored.queue_snapshot().len(), 3);
    assert!(restored.subscriptions()[0].automatic);
    assert!(source.accept(&restored.0, &uri, &versions[0]).is_err());
    restored.subscription_action(&id, "unsubscribe").await?;
    assert!(restored.subscriptions().is_empty());
    assert_eq!(restored.queue_snapshot().len(), 3);
    restored.shutdown().await?;
    publisher.shutdown().await?;
    cancel.cancel();
    fs::remove_dir_all(root)?;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn feed_revisions_and_selected_items() -> Result<()> {
    use std::fs;
    let root = std::env::temp_dir().join(format!("zt-feed-{:032x}", rand::random::<u128>()));
    let build = |name: &str| {
        Client::builder()
            .listen(([127, 0, 0, 1], 0).into())
            .trackers(false)
            .dht(false)
            .download_dir(root.join(name))
            .build()
    };
    let client = build("src").await?;
    let dst = build("dst").await?;
    fs::write(root.join("src/movie"), b"movie")?;
    let raw = client.seed("movie").await?.metainfo()?;
    for name in ["head", "next"] {
        let dir = root.join("src").join(name);
        fs::create_dir(&dir)?;
        fs::write(dir.join("z.torrent"), &raw)?;
        fs::write(dir.join("note"), name)?;
    }
    let options = FeedOptions {
        items: vec!["z.torrent".into(), "note".into()],
        source: Some(format!("magnet:?xs=urn:btpk:{}", "11".repeat(32))),
        ..Default::default()
    };
    let head = client.seed_feed("head", options.clone(), vec![]).await?;
    let info = head.info()?;
    assert_eq!(info.feed.as_ref().unwrap().items, [0, 1]);
    assert_eq!(info.files[1].offset, 16384);
    assert_eq!(head.feed_item(0).await?, raw);
    assert!(head.feed_item(1).await.is_err());
    assert!(
        client
            .seed_feed(
                "next",
                FeedOptions {
                    archive: true,
                    ..options.clone()
                },
                vec![]
            )
            .await
            .is_err()
    );
    let revision = client
        .seed_feed(
            "next",
            FeedOptions {
                prev: Some(head.magnet()?),
                ..options
            },
            vec![],
        )
        .await?;
    let copy = dst
        .add_with(
            head.metainfo()?.as_slice(),
            AddOptions {
                peers: vec![client.local_addr()],
                ..Default::default()
            },
        )
        .await?;
    tokio::time::timeout(std::time::Duration::from_secs(8), copy.wait()).await??;
    assert_eq!(dst.torrents().len(), 1);
    let next = dst
        .0
        .add(
            revision.metainfo()?,
            super::Options {
                reuse_feed: Some(head.info_hash()?),
                paused: true,
                ..Default::default()
            },
            false,
            false,
            None,
        )
        .await?;
    assert_eq!(next.progress.lock().verified, [true, false]);
    assert_eq!(next.reused_bytes, raw.len());
    assert_eq!(fs::read(root.join("dst/next/z.torrent"))?, raw);
    assert_eq!(fs::read(root.join("dst/head/note"))?, b"head");
    let child = dst.add_feed_item(copy.session_id(), 0).await?;
    assert_eq!(child.metainfo()?, raw);
    dst.shutdown().await?;
    client.shutdown().await?;
    fs::remove_dir_all(root)?;
    Ok(())
}
