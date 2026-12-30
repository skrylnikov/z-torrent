//! Native torrent session. IP discovery and WebTorrent signaling feed a shared peer loop.

mod announce;
pub mod api;
#[cfg(feature = "sqlite")]
mod catalog;
mod chunks;
mod commands;
#[cfg(feature = "sqlite")]
mod database;
mod events;
mod fast;
mod feed;
mod http;
mod limit;
#[cfg(feature = "bench")]
mod mapped;
mod memory;
mod mse;
mod nat_pmp;
mod network;
mod peer;
mod peer_budget;
mod pex;
mod policy;
mod ports;
#[cfg(feature = "bench")]
mod prehash;
mod recovery;
mod registry;
mod resume;
#[cfg(feature = "webrtc")]
mod rtc;
mod scheduler;
mod scrape;
mod selection;
#[cfg(feature = "webrtc")]
mod signaling;
#[cfg(not(feature = "webrtc"))]
#[path = "no_rtc.rs"]
mod signaling;
#[cfg(feature = "sqlite")]
mod signing;
mod startup;
mod storage;
#[cfg(feature = "sqlite")]
mod subscriptions;
mod super_seed;
mod torrent;
mod update;
mod v2;
mod webseed;
#[cfg(windows)]
mod windows;
#[cfg(feature = "bench")]
mod writer;

use super::*;
use announce::UdpTrackerClient;
use librqbit_core::{Id32, magnet::Magnet};
use limit::Limit;
use parking_lot::Mutex;
use sha1::{Digest, Sha1};
use std::{
    collections::HashMap,
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};
use storage::{Layout, Store};
use tokio::{net::TcpListener, sync::Semaphore};
use torrent::{Progress, Torrent};
use z_torrent_dht::Dht;

pub(super) struct Native {
    pub cancel: CancellationToken,
    stopped: tokio::sync::OnceCell<()>,
    events: Arc<events::Events>,
    backend: chunks::Backend,
    read_ahead: usize,
    rebuffer_ms: u32,
    playback_bps: Option<u32>,
    fast_resume: bool,
    memory: Arc<memory::Memory>,
    root: PathBuf,
    download_dir: Mutex<PathBuf>,
    state: Option<PathBuf>,
    #[cfg(feature = "sqlite")]
    catalog: Option<Arc<catalog::Catalog>>,
    #[cfg(feature = "sqlite")]
    database: Option<database::Database>,
    torrents: Mutex<registry::Registry>,
    seed_files: Arc<storage::SeedFiles>,
    busy_seeds: Mutex<HashSet<usize>>,
    // Lock order: additions before mutations. Controls only need mutations.
    additions: Arc<tokio::sync::RwLock<()>>,
    folders: Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    mutations: tokio::sync::Mutex<()>,
    next_id: AtomicUsize,
    download_slots: AtomicUsize,
    listen: SocketAddr,
    announce: u16,
    public_incoming: AtomicUsize,
    live_incoming: [AtomicUsize; 2],
    mapping: Option<nat_pmp::Mapping>,
    v4: bool,
    tcp: bool,
    recovery: tokio::sync::watch::Sender<[usize; 2]>,
    routes: Mutex<HashMap<SocketAddr, network::Route>>,
    encryption: Encryption,
    pex: bool,
    #[cfg(feature = "webrtc")]
    rtc: Option<rtc::Settings>,
    #[cfg(feature = "webrtc")]
    sockets: Arc<signaling::Sockets>,
    http: Option<http::Server>,
    web: Option<webseed::Client>,
    utp: Option<Arc<z_torrent_utp::UtpSocketUdp>>,
    lsd: Option<librqbit_lsd::LocalServiceDiscovery>,
    peer_limit: Option<usize>,
    session_peer_limit: usize,
    peer_slots: Arc<Semaphore>,
    upload_slots: usize,
    super_seed: bool,
    incoming: Arc<Semaphore>,
    id: Id20,
    dht: Vec<Arc<Dht>>,
    item_watches: Mutex<HashMap<u64, tokio_util::sync::DropGuard>>,
    #[cfg(feature = "sqlite")]
    subscriptions: Mutex<subscriptions::Subscriptions>,
    updates: Mutex<HashMap<[u8; 20], (u64, Id20)>>,
    read_only_seeds: bool,
    public_trackers_only: bool,
    tracker_retries: Arc<announce::Retries>,
    trackers: Option<(announce::TrackerHttp, UdpTrackerClient)>,
    down: Arc<Limit>,
    up: Limit,
}

#[derive(Default, serde::Serialize, Deserialize)]
struct Options {
    #[serde(default)]
    policy: policy::Policy,
    #[serde(skip)]
    reserved_id: Option<usize>,
    #[serde(skip)]
    seed_resume: Option<Vec<u8>>,
    #[serde(skip)]
    reuse_feed: Option<String>,
    #[serde(default)]
    reused_bytes: usize,
    #[serde(default)]
    read_only: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subfolder: Option<String>,
    peers: Vec<SocketAddr>,
    selected: Option<HashSet<usize>>,
    #[serde(default)]
    spans: Vec<selection::Span>,
    #[serde(default)]
    strategy: Strategy,
    paused: bool,
    base: PathBuf,
}

impl Native {
    fn uses_database(&self) -> bool {
        #[cfg(feature = "sqlite")]
        {
            self.database.is_some()
        }
        #[cfg(not(feature = "sqlite"))]
        {
            false
        }
    }
    fn webrtc_backend(&self) -> Option<&'static str> {
        #[cfg(feature = "webrtc")]
        {
            self.rtc.as_ref().map(rtc::Settings::backend)
        }
        #[cfg(not(feature = "webrtc"))]
        {
            None
        }
    }

    pub fn subscribe(&self, wake: Option<Box<dyn Fn() + Send>>) {
        self.events.subscribe(wake);
    }

    fn ensure_open(&self) -> Result<()> {
        ensure!(!self.cancel.is_cancelled(), "session closed");
        Ok(())
    }

    async fn mutation(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        let guard = self.mutations.lock().await;
        self.ensure_open()?;
        Ok(guard)
    }

    pub async fn stop(&self) -> Result<()> {
        self.cancel.cancel();
        self.stopped
            .get_or_try_init(|| self.finish_shutdown())
            .await?;
        Ok(())
    }

    async fn finish_shutdown(&self) -> Result<()> {
        let _add = self.additions.write().await;
        let _guard = self.mutations.lock().await;
        let jobs: Vec<_> = self.torrents.lock().values().cloned().collect();
        for dht in &self.dht {
            dht.save().await;
        }
        let mut failure = None;
        for t in &jobs {
            // Wait for writes that passed the cancellation check before sampling dirty flags.
            drop(t.writes.write());
            let limited = t.progress.lock().policy.limits != policy::SeedLimits::default();
            if limited && let Err(e) = self.save(t, false) {
                failure.get_or_insert(e.context("saving seed limits"));
            }
        }
        drop(_guard);
        #[cfg(feature = "sqlite")]
        if let Err(e) = self.sample(database::Sample::Shutdown) {
            failure.get_or_insert(e.context("saving transfer statistics"));
        }
        if self.fast_resume
            && !self.uses_database()
            && let Some(dir) = &self.state
        {
            for torrent in jobs {
                if let Err(e) = torrent.checkpoint(dir) {
                    failure.get_or_insert(e.context("saving resume data"));
                }
            }
        }
        if let Some(mapping) = &self.mapping {
            mapping.stopped().await;
        }
        failure.map_or(Ok(()), Err)
    }

    fn limits(&self, down: Option<NonZeroU32>, up: Option<NonZeroU32>) -> Result<Value> {
        for r in [down, up].into_iter().flatten() {
            ensure!(r.get() >= BLOCK as u32, "rate below one block per second");
        }
        self.down.set(down);
        self.up.set(up);
        Ok(json!({"download_bps":down,"upload_bps":up}))
    }
}
