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
        Ok(Client(Native::open(cfg, root, state).await?))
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

impl Client {
    /// Configure an independent native session.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::default()
    }

    /// Local TCP address after binding.
    pub fn local_addr(&self) -> SocketAddr {
        self.0.listen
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
#[derive(Debug, Clone)]
pub struct FileInfo {
    /// Path within the torrent layout.
    pub path: PathBuf,
    /// File size in bytes.
    pub length: usize,
    /// Offset in the torrent payload.
    pub offset: usize,
}

/// Snapshot of the torrent's transfer counters.
#[derive(Debug, Clone)]
pub struct Status {
    /// Torrent name from the metainfo.
    pub name: String,
    /// Full payload size in bytes.
    pub total_bytes: usize,
    /// Verified bytes.
    pub progress_bytes: usize,
    /// Payload bytes sent.
    pub uploaded_bytes: u64,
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
    /// All selected pieces have been verified.
    pub finished: bool,
    /// Transfer is paused.
    pub paused: bool,
}

impl Torrent {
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
            name: layout.name.clone(),
            total_bytes: layout.size,
            progress_bytes: p.bytes,
            uploaded_bytes: job.uploaded.load(Ordering::Relaxed),
            received_bytes: job.received.load(Ordering::Relaxed),
            download_bps,
            upload_bps,
            error: p.error.clone(),
            peers: p.peers.len(),
            finished: p.finished(),
            paused: p.active.is_none(),
        })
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
