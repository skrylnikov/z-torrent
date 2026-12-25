//! Native torrent session. IP discovery and WebTorrent signaling feed a shared peer loop.
mod announce;
pub mod api;
mod chunks;
#[cfg(feature = "sqlite")]
mod database;
mod events;
mod fast;
mod http;
mod limit;
#[cfg(feature = "bench")]
mod mapped;
mod memory;
mod mse;
mod nat_pmp;
mod network;
mod peer;
mod pex;
mod policy;
mod ports;
#[cfg(feature = "bench")]
mod prehash;
mod resume;
#[cfg(feature = "webrtc")]
mod rtc;
mod scheduler;
mod selection;
#[cfg(feature = "webrtc")]
mod signaling;
#[cfg(not(feature = "webrtc"))]
#[path = "no_rtc.rs"]
mod signaling;
mod storage;
mod torrent;
mod v2;
mod webseed;
#[cfg(windows)]
mod windows;
#[cfg(feature = "bench")]
mod writer;

use super::*;
use announce::UdpTrackerClient;
use librqbit_core::{Id32, magnet::Magnet};
use librqbit_dht::{
    Dht, DhtBuilder, DhtConfig, DhtPersistenceConfig, PersistentDht, dht_listen_addr,
};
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

pub(super) struct Native {
    pub cancel: CancellationToken,
    events: Arc<events::Events>,
    backend: chunks::Backend,
    read_ahead: usize,
    fast_resume: bool,
    memory: Arc<memory::Memory>,
    root: PathBuf,
    download_dir: Mutex<PathBuf>,
    state: Option<PathBuf>,
    #[cfg(feature = "sqlite")]
    database: Option<Mutex<database::Database>>,
    torrents: Mutex<HashMap<usize, Arc<Torrent>>>,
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
    encryption: Encryption,
    pex: bool,
    #[cfg(feature = "webrtc")]
    rtc: Option<rtc::Settings>,
    http: Option<http::Server>,
    web: Option<webseed::Client>,
    utp: Option<Arc<librqbit_utp::UtpSocketUdp>>,
    lsd: Option<librqbit_lsd::LocalServiceDiscovery>,
    peer_limit: usize,
    upload_slots: usize,
    incoming: Arc<Semaphore>,
    id: Id20,
    dht: Option<Dht>,
    trackers: Option<(reqwest::Client, UdpTrackerClient)>,
    down: Limit,
    up: Limit,
}

#[derive(Default, serde::Serialize, Deserialize)]
struct Options {
    #[serde(default)]
    policy: policy::Policy,
    #[serde(skip)]
    reserved_id: Option<usize>,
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
    fn webrtc_enabled(&self) -> bool {
        #[cfg(feature = "webrtc")]
        {
            self.rtc.is_some()
        }
        #[cfg(not(feature = "webrtc"))]
        {
            false
        }
    }

    pub fn subscribe(&self, wake: Option<Box<dyn Fn() + Send>>) {
        self.events.subscribe(wake);
    }

    pub async fn stop(&self) {
        let _guard = self.mutations.lock().await;
        let jobs: Vec<_> = self.torrents.lock().values().cloned().collect();
        for t in jobs {
            let limited = t.progress.lock().policy.limits != policy::SeedLimits::default();
            if limited && let Err(e) = self.save(&t, false) {
                eprintln!("saving seed limits: {e}")
            }
        }
        drop(_guard);
        #[cfg(feature = "sqlite")]
        if let Err(e) = self.sample(true) {
            eprintln!("saving transfer statistics: {e}")
        }
        if self.fast_resume
            && !self.uses_database()
            && let Some(dir) = &self.state
        {
            for torrent in self.torrents.lock().values() {
                // A failed snapshot only costs a full check on the next open.
                let _ = torrent.checkpoint(dir);
            }
        }
        if let Some(mapping) = &self.mapping {
            mapping.stopped().await;
        }
    }

    pub async fn open(
        mut cfg: Config,
        root: PathBuf,
        state: Option<PathBuf>,
        sqlite: bool,
    ) -> Result<Arc<Self>> {
        ensure!(
            !sqlite || cfg!(feature = "sqlite"),
            "SQLite support disabled"
        );
        let backend = chunks::Backend::new(&cfg)?;
        ensure!(
            matches!(backend, chunks::Backend::Disk) || state.is_none(),
            "state_dir requires disk storage"
        );
        let fast_resume = cfg.fast_resume.unwrap_or(false);
        ensure!(
            !fast_resume || state.is_some(),
            "fast_resume requires state_dir"
        );
        let limit = cfg.buffer_bytes.unwrap_or(64 << 20);
        let cache = cfg
            .cache_bytes
            .unwrap_or(if matches!(backend, chunks::Backend::Ram(..)) {
                0
            } else {
                8 << 20
            });
        ensure!(
            limit >= BLOCK && (cache == 0 || cache >= 65536),
            "buffer_bytes must be >=16384 and cache_bytes zero or >=65536"
        );
        let tcp = cfg.tcp.unwrap_or(true);
        let encryption = cfg.tcp_encryption.unwrap_or_default();
        ensure!(
            tcp || encryption == Encryption::Off,
            "tcp_encryption requires TCP"
        );
        let ip = tcp || cfg.utp.unwrap_or(false);
        #[cfg(not(feature = "webrtc"))]
        ensure!(
            !cfg.webrtc.unwrap_or(false) && cfg.ice_servers.as_ref().is_none_or(|v| v.is_empty()),
            "WebRTC requires the webrtc feature"
        );
        #[cfg(feature = "webrtc")]
        let rtc = rtc::Settings::new(&cfg)?;
        let web = cfg
            .web_seeds
            .unwrap_or(false)
            .then(webseed::Client::new)
            .transpose()?;
        ensure!(
            ip || cfg.webrtc.unwrap_or(false) || web.is_some(),
            "enable TCP, uTP, WebRTC or Web Seeds"
        );
        let http = http::Server::bind(cfg.http_listen, cfg.http_origin.take()).await?;
        let v4 = cfg.ipv4_only.unwrap_or(false);
        let bind = cfg.listen.unwrap_or_else(|| {
            if v4 {
                ([0; 4], 0).into()
            } else {
                ([0; 8], 0).into()
            }
        });
        ensure!(!v4 || bind.is_ipv4(), "IPv4 address required");
        let cancel = CancellationToken::new();
        let guard = cancel.clone().drop_guard();
        let mut listen = bind;
        let mut listeners = Vec::new();
        if tcp {
            let socket = TcpListener::bind(bind).await?;
            listen = socket.local_addr()?;
            listeners.push(network::Listener::Tcp(socket));
        }
        let utp = if cfg.utp.unwrap_or(false) {
            let socket = librqbit_utp::UtpSocketUdp::new_udp_with_opts(
                listen,
                librqbit_utp::SocketOpts {
                    cancellation_token: cancel.child_token(),
                    ..Default::default()
                },
                Default::default(),
            )
            .await?;
            listen = socket.bind_addr();
            listeners.push(network::Listener::Utp(socket.clone()));
            Some(socket)
        } else {
            None
        };
        let mapping = nat_pmp::Mapping::start(&cfg, listen, cancel.clone()).await?;
        let lsd = if ip && cfg.local_discovery.unwrap_or(false) {
            Some(
                librqbit_lsd::LocalServiceDiscovery::new(
                    librqbit_lsd::LocalServiceDiscoveryOptions {
                        cancel_token: cancel.child_token(),
                        ..Default::default()
                    },
                )
                .await?,
            )
        } else {
            None
        };
        let dht = if !ip || !cfg.dht.unwrap_or(true) {
            None
        } else if let Some(dir) = &state {
            Some(
                PersistentDht::create(
                    DhtPersistenceConfig {
                        config_filename: Some(dir.join("dht.json")),
                        ..Default::default()
                    },
                    cfg.dht_port,
                    v4,
                    cfg.bootstrap,
                    Some(cancel.child_token()),
                    None,
                )
                .await?,
            )
        } else {
            Some(
                DhtBuilder::with_config(DhtConfig {
                    bootstrap_addrs: cfg.bootstrap,
                    cancellation_token: Some(cancel.child_token()),
                    listen_addr: Some(dht_listen_addr(cfg.dht_port, None, v4)),
                    ..Default::default()
                })
                .await?,
            )
        };
        let trackers = if ip && cfg.trackers.unwrap_or(true) {
            Some((
                reqwest::Client::builder()
                    .user_agent("Z-Torrent/0.1")
                    .build()?,
                UdpTrackerClient::new(cancel.child_token(), None).await?,
            ))
        } else {
            None
        };
        let mut id = rand::random::<[u8; 20]>();
        id[..8].copy_from_slice(b"-ZT0100-");
        let client = Arc::new(Self {
            events: Arc::default(),
            backend,
            read_ahead: cfg.read_ahead_bytes.unwrap_or(2 << 20),
            fast_resume,
            memory: memory::Memory::new(limit, cache),
            root,
            download_dir: Mutex::default(),
            #[cfg(feature = "sqlite")]
            database: if sqlite {
                Some(Mutex::new(database::Database::open(
                    state.as_deref().context("SQLite requires state_dir")?,
                )?))
            } else {
                None
            },
            state,
            torrents: Mutex::default(),
            mutations: tokio::sync::Mutex::new(()),
            next_id: AtomicUsize::new(0),
            download_slots: AtomicUsize::new(cfg.download_slots.unwrap_or_default()),
            cancel,
            listen,
            public_incoming: AtomicUsize::new(0),
            live_incoming: Default::default(),
            announce: mapping
                .as_ref()
                .map(|m| m.port)
                .or(cfg.announce_port)
                .unwrap_or(listen.port()),
            mapping,
            v4,
            tcp,
            encryption,
            pex: cfg.ut_pex.unwrap_or(true),
            #[cfg(feature = "webrtc")]
            rtc,
            http: http.as_ref().map(|(server, _)| server.clone()),
            web,
            utp,
            lsd,
            upload_slots: cfg.upload_slots.unwrap_or(4),
            peer_limit: cfg.peer_limit.unwrap_or(48).min(512),
            incoming: Arc::new(Semaphore::new(128)),
            id: Id20::new(id),
            dht,
            trackers,
            down: Limit::default(),
            up: Limit::default(),
        });
        client.limits(cfg.download_bps, cfg.upload_bps)?;
        #[cfg(feature = "sqlite")]
        if let Some(db) = &client.database {
            let hashes = db.lock().hashes()?;
            for hash in hashes {
                let (raw, opts, previous) = db.lock().load(&hash)?;
                ensure!(
                    !opts.base.is_absolute() || cfg.download_roots.contains(&opts.base),
                    "unapproved download directory"
                );
                client.add(raw, opts, true, false, Some(previous)).await?;
            }
            let weak = Arc::downgrade(&client);
            tokio::spawn(async move {
                let mut tick = 0;
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    let Some(c) = weak.upgrade() else { break };
                    if c.cancel.is_cancelled() {
                        break;
                    }
                    tick = (tick + 1) % 15;
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Err(e) = c.sample(tick == 0) {
                            eprintln!("saving transfer statistics: {e}")
                        }
                    })
                    .await;
                }
            });
        }
        if !client.uses_database()
            && let Some(dir) = &client.state
        {
            for file in fs::read_dir(dir)? {
                let path = file?.path();
                if path.extension().is_none_or(|e| e != "ztstate") {
                    continue;
                }
                let opts: Options = serde_json::from_slice(&fs::read(&path)?)?;
                if opts.base.is_absolute() {
                    ensure!(
                        cfg.download_roots.contains(&opts.base),
                        "unapproved download directory"
                    );
                }
                let raw = fs::read(path.with_extension("torrent"))?;
                client.add(raw, opts, true, false, Some([0, 0])).await?;
            }
        }
        if ip && cfg.upnp.unwrap_or(false) {
            let forward = librqbit_upnp::UpnpPortForwarder::new(vec![client.announce], None, None)?;
            let token = client.cancel.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _=token.cancelled()=>(),
                    _=forward.run_forever()=>(),
                }
            });
        }
        if let Some((server, listener)) = http {
            tokio::spawn(server.run(client.clone(), listener));
        }
        for listener in listeners {
            tokio::spawn(client.clone().listen(listener));
        }
        client.monitor();
        guard.disarm();
        Ok(client)
    }

    fn limits(&self, down: Option<NonZeroU32>, up: Option<NonZeroU32>) -> Result<Value> {
        for r in [down, up].into_iter().flatten() {
            ensure!(r.get() >= BLOCK as u32, "rate below one block per second");
        }
        self.down.set(down);
        self.up.set(up);
        Ok(json!({"download_bps":down,"upload_bps":up}))
    }

    fn save(&self, t: &Torrent, new: bool) -> Result<()> {
        self.save_peers(t, new, &t.addresses.borrow().manual)
    }

    fn validate_root(&self, path: &std::path::Path) -> Result<()> {
        ensure!(
            path.is_dir() && path.canonicalize()? == path,
            "download directory unavailable: {}",
            path.display()
        );
        if let Some(state) = &self.state {
            ensure!(
                !state.starts_with(path) && !path.starts_with(state),
                "keep session state separate from downloads"
            );
        }
        Ok(())
    }

    fn save_peers(&self, t: &Torrent, new: bool, manual: &[SocketAddr]) -> Result<()> {
        let Some(dir) = &self.state else {
            return Ok(());
        };
        let l = &t.store.layout;
        let path = dir.join(l.hash.as_string());
        if new && !self.uses_database() {
            fs::write(path.with_extension("part"), &t.raw)?;
            fs::rename(path.with_extension("part"), path.with_extension("torrent"))?;
        }
        let p = t.progress.lock();
        let base = if p.subfolder.is_some() {
            l.base.parent().context("missing category parent")?
        } else {
            &l.base
        };
        let opts = Options {
            policy: p.policy.clone(),
            reserved_id: None,
            labels: p.labels.clone(),
            subfolder: p.subfolder.clone(),
            peers: manual.to_vec(),
            selected: p.selected.clone(),
            spans: p.spans.clone(),
            strategy: p.strategy(),
            paused: p.active.is_none() && !p.policy.queued,
            base: base.strip_prefix(&self.root).unwrap_or(base).to_owned(),
        };
        drop(p);
        #[cfg(feature = "sqlite")]
        if let Some(db) = &self.database {
            return db.lock().save(t, new, &opts);
        }
        fs::write(path.with_extension("tmp"), serde_json::to_vec(&opts)?)?;
        fs::rename(path.with_extension("tmp"), path.with_extension("ztstate"))?;
        Ok(())
    }

    async fn add(
        self: &Arc<Self>,
        raw: Vec<u8>,
        opts: Options,
        overwrite: bool,
        created: bool,
        previous: Option<[u64; 2]>,
    ) -> Result<Arc<Torrent>> {
        let _guard = self.mutations.lock().await;
        let storage_root = if opts.base.is_absolute() {
            self.validate_root(&opts.base)?;
            &opts.base
        } else {
            ensure!(
                opts.base
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_))),
                "invalid base"
            );
            &self.root
        };
        let mut destination = self.root.join(&opts.base);
        if let Some(subfolder) = &opts.subfolder {
            destination.push(storage::component(subfolder.as_bytes())?);
        }
        let layout = Layout::parse(&raw, &destination)?;
        {
            let torrents = self.torrents.lock();
            if let Some(t) = torrents
                .values()
                .find(|t| t.store.layout.hash == layout.hash)
            {
                return Ok(t.clone());
            }
            if matches!(self.backend, chunks::Backend::Disk) {
                let paths: HashSet<_> = layout
                    .files
                    .iter()
                    .map(|f| layout.folder.join(&f.path))
                    .collect();
                for t in torrents.values() {
                    let l = &t.store.layout;
                    ensure!(
                        !l.files
                            .iter()
                            .any(|f| paths.contains(&l.folder.join(&f.path))),
                        "output path already in use"
                    );
                }
            }
        }
        if let Some(files) = &opts.selected {
            ensure!(
                files.iter().all(|&i| i < layout.files.len()),
                "invalid file index"
            );
        }
        ensure!(
            layout.piece.min(layout.size) <= self.memory.limit,
            "piece exceeds buffer_bytes"
        );
        let store = match self.backend.chunks() {
            Some(chunks) => Store::custom(layout, chunks),
            None => Store::open(storage_root, layout, overwrite)?,
        };
        let id = opts
            .reserved_id
            .unwrap_or_else(|| self.next_id.fetch_add(1, Ordering::Relaxed));
        let mut torrent = Torrent::new(
            id,
            raw,
            store,
            opts.peers,
            opts.selected,
            opts.strategy,
            self.cancel.child_token(),
        )?;
        torrent.previous = previous.unwrap_or_default();
        let p = torrent.progress.get_mut();
        p.policy = opts.policy;
        p.policy.uploaded = previous.unwrap_or_default()[1];
        p.labels = opts.labels;
        p.subfolder = opts.subfolder;
        p.picker.ahead.limit = self.read_ahead;
        if !opts.spans.is_empty() {
            ensure!(
                opts.spans.len() <= 1024
                    && opts
                        .spans
                        .iter()
                        .all(|s| s.start <= s.end && s.end < torrent.store.layout.count()),
                "invalid saved range"
            );
            p.spans = opts.spans;
            p.select(&torrent.store.layout, p.selected.clone())?;
        }
        torrent.memory = self.memory.clone();
        torrent.events = self.events.clone();
        if self.fast_resume {
            torrent.track_files()?;
        }
        #[cfg(feature = "sqlite")]
        if let Some(db) = &self.database
            && previous.is_some()
        {
            torrent.resume_bits = db.lock().resume(&torrent)?;
        }
        if !self.uses_database()
            && let Some(dir) = &self.state
        {
            let path = dir
                .join(torrent.store.layout.hash.as_string())
                .with_extension("ztresume");
            if previous.is_some() {
                torrent.resume_bits = torrent.restore_bits(&path);
            }
            let _ = fs::remove_file(path);
        }
        if overwrite {
            torrent = tokio::task::spawn_blocking(move || -> Result<Torrent> {
                torrent.scan(created)?;
                Ok(torrent)
            })
            .await??;
        }
        let t = Arc::new(torrent);
        if !opts.paused {
            if self.download_slots.load(Ordering::Relaxed) > 0 {
                t.progress.lock().policy.queued = true;
            } else {
                t.progress.lock().active = Some(t.removed.child_token());
            }
        }
        if previous.is_none() {
            self.save(&t, true)?;
        }
        self.torrents.lock().insert(id, t.clone());
        self.events.push(id,"added",json!({"hash":t.store.layout.hash.as_string(),"finished":t.progress.lock().finished(),"paused":opts.paused}));
        if t.progress.lock().policy.queued {
            self.schedule(false)?;
        } else {
            self.launch(&t);
        }
        Ok(t)
    }

    fn torrent(&self, id: usize) -> Result<Arc<Torrent>> {
        self.torrents
            .lock()
            .get(&id)
            .cloned()
            .context("unknown torrent")
    }

    async fn unregister(self: &Arc<Self>, id: usize, delete: bool) -> Result<()> {
        let _guard = self.mutations.lock().await;
        let t = self.torrent(id)?;
        let files = if delete {
            t.store.payload_paths()?
        } else {
            Vec::new()
        };
        {
            let mut jobs = self.torrents.lock();
            #[cfg(feature = "sqlite")]
            if let Some(db) = &self.database {
                db.lock().remove(&t)?;
            }
            if !self.uses_database()
                && let Some(dir) = &self.state
            {
                let path = dir.join(t.store.layout.hash.as_string());
                fs::remove_file(path.with_extension("ztstate"))?;
                let _ = fs::remove_file(path.with_extension("ztresume"));
                let _ = fs::remove_file(path.with_extension("torrent"));
            }
            jobs.remove(&id);
        }
        self.events.push(id, "removed", json!({}));
        // Wait for ongoing positional writes before the same paths can be reused.
        let _drain = t.writes.write();
        t.removed.cancel();
        self.memory.forget(id);
        t.notify_state_change();
        for path in files {
            fs::remove_file(path)?;
        }
        drop(_drain);
        self.schedule(false)
    }

    async fn register(
        self: &Arc<Self>,
        cmd: Command,
        data: &[u8],
        labels: Vec<String>,
        subfolder: Option<String>,
    ) -> Result<Arc<Torrent>> {
        match cmd {
            Command::Add {
                strategy,
                url_list,
                magnet,
                peers,
                only_files,
                overwrite,
                paused,
            } => {
                let base = self.download_dir.lock().clone();
                let mut peers = peers.unwrap_or_default();
                let mut selected = only_files;
                let raw = if let Some(uri) = magnet {
                    let (raw, addr, selection) = self.resolve(&uri, &peers).await?;
                    if let Some(addr) = addr
                        && !peers.contains(&addr)
                    {
                        peers.push(addr);
                    }
                    if selected.is_none() {
                        selected = selection;
                    }
                    raw
                } else {
                    data.to_vec()
                };
                ensure!(
                    self.web.is_some() || url_list.as_ref().is_none_or(Vec::is_empty),
                    "enable web_seeds for url_list"
                );
                let raw = webseed::merge(raw, url_list.unwrap_or_default())?;
                let options = Options {
                    labels,
                    subfolder,
                    base,
                    peers,
                    strategy: strategy.unwrap_or_default(),
                    selected: selected.map(|v| v.into_iter().collect()),
                    paused: paused.unwrap_or(false),
                    ..Default::default()
                };
                self.add(raw, options, overwrite.unwrap_or(false), false, None)
                    .await
            }
            Command::Seed {
                url_list,
                version,
                path,
                trackers,
                piece_length,
            } => {
                ensure!(
                    matches!(self.backend, chunks::Backend::Disk),
                    "path seeding requires disk storage"
                );
                let path = self.root.join(path).canonicalize()?;
                ensure!(
                    path.starts_with(&self.root) && path != self.root,
                    "seed must be under the download root"
                );
                let base = path.parent().unwrap().strip_prefix(&self.root)?.to_owned();
                let cancel = self.cancel.clone();
                let urls = trackers.unwrap_or_default();
                let raw = tokio::task::spawn_blocking(move || {
                    let piece = piece_length.unwrap_or(256 << 10) as usize;
                    match version.unwrap_or(Version::V1) {
                        Version::V1 => storage::create(&path, piece, &urls, &cancel),
                        kind => v2::create(&path, piece, &urls, &cancel, kind == Version::Hybrid),
                    }
                })
                .await??;
                let raw = webseed::merge(raw, url_list.unwrap_or_default())?;
                self.add(
                    raw,
                    Options {
                        base,
                        ..Default::default()
                    },
                    true,
                    true,
                    None,
                )
                .await
            }
            _ => bail!("expected add or seed"),
        }
    }

    pub async fn execute(self: &Arc<Self>, cmd: Command, data: &[u8]) -> Result<Vec<u8>> {
        let value = match cmd {
            Command::Events {
                after,
                limit,
                wait,
                include_stats,
            } => {
                let mut page = self
                    .events
                    .read(
                        after.unwrap_or(0),
                        limit.unwrap_or(64),
                        wait.unwrap_or(false),
                    )
                    .await?;
                if include_stats.unwrap_or(false) {
                    page["torrents"] =
                        Value::Array(self.torrents.lock().values().map(|t| t.stats()).collect());
                }
                page
            }
            Command::AddPeer { id, addr } | Command::RemovePeer { id, addr } => {
                let _guard = self.mutations.lock().await;
                let t = self.torrent(id)?;
                let add = matches!(cmd, Command::AddPeer { .. });
                ensure!(
                    self.eligible(addr),
                    "invalid IP peer or disabled IP transport"
                );
                let mut addresses = t.addresses.borrow().clone();
                let changed = if add {
                    ensure!(
                        addresses.manual.len() < 1024 || addresses.manual.contains(&addr),
                        "manual peer limit"
                    );
                    addresses.blocked.remove(&addr);
                    if addresses.manual.contains(&addr) {
                        false
                    } else {
                        addresses.manual.push(addr);
                        true
                    }
                } else {
                    ensure!(
                        addresses.blocked.len() < 1024 || addresses.blocked.contains(&addr),
                        "suppressed peer limit"
                    );
                    addresses.manual.retain(|a| *a != addr);
                    addresses.blocked.insert(addr)
                };
                if changed {
                    self.save_peers(&t, false, &addresses.manual)?;
                    self.events.push(
                        id,
                        if add { "peer_added" } else { "peer_removed" },
                        json!({"addr":addr}),
                    );
                    t.addresses.send_replace(addresses);
                }
                json!({"changed":changed})
            }
            Command::Info => {
                let dht = self
                    .dht
                    .as_ref()
                    .map(|d| json!({"addr":d.listen_addr(),"stats":d.stats()}));
                json!({"engine":"native","event_stats":true,"storage":self.backend.info(),"read_ahead_bytes":self.read_ahead,"fast_resume":self.fast_resume,"memory":self.memory.stats(),"tcp_encryption":self.encryption,"upload_slots":self.upload_slots,"webrtc":self.webrtc_enabled(),"ut_pex":self.pex,
                    "web_seeds":self.web.is_some(),"http_base":self.http.as_ref().map(|h|&h.base),"listen":self.listen,"announce_port":self.announce,"nat_pmp":self.mapping.as_ref().map(|m|m.status()),"dht":dht,
                    "limits":{"download_bps":self.down.rate(),"upload_bps":self.up.rate()}})
            }
            Command::List => Value::Array(
                self.torrents
                    .lock()
                    .values()
                    .map(|t| t.summary(false))
                    .collect(),
            ),
            Command::Inspect => Layout::parse(data, &self.root)?.inspect(),
            Command::Discover { hash } => {
                let mut stream = self
                    .dht
                    .as_ref()
                    .context("DHT disabled")?
                    .get_peers(hash.0, None);
                let mut peers = HashSet::from([stream.next().await.context("DHT stopped")?]);
                let _ = timeout(Duration::from_millis(250), async {
                    while peers.len() < 64 {
                        let Some(p) = stream.next().await else { break };
                        peers.insert(p);
                    }
                })
                .await;
                json!({"peers":peers})
            }
            Command::Resolve { magnet, peers } => {
                return Ok(self.resolve(&magnet, &peers.unwrap_or_default()).await?.0);
            }
            Command::Add { .. } | Command::Seed { .. } => {
                let seed = matches!(cmd, Command::Seed { .. });
                let t = self.register(cmd, data, Vec::new(), None).await?;
                let mut result = t.summary(false);
                if seed {
                    result["magnet"] = json!(t.store.layout.magnet()?);
                }
                result
            }
            Command::Metainfo { id } => return Ok(self.torrent(id)?.raw.clone()),
            Command::Status { id } => {
                let t = self.torrent(id)?;
                let mut value = t.summary(true);
                value["magnet"] = json!(t.store.layout.magnet()?);
                value["private"] = json!(t.store.layout.private);
                if let Some(server) = &self.http {
                    server.urls(&t.store.layout, &mut value);
                }
                value
            }
            Command::Peers { id } => self.torrent(id)?.peer_stats(),
            Command::Read {
                id,
                file,
                offset,
                length,
            } => return self.torrent(id)?.read(file, offset, length).await,
            Command::Wait { id } => {
                let t = self.torrent(id)?;
                t.wait(&t.changed, Progress::finished).await?;
                t.summary(false)
            }
            Command::Limits {
                download_bps,
                upload_bps,
            } => self.limits(download_bps, upload_bps)?,
            Command::Remove { id } => {
                self.unregister(id, false).await?;
                json!({})
            }
            Command::Pause { id } | Command::Resume { id } => {
                let _guard = self.mutations.lock().await;
                let t = self.torrent(id)?;
                let resume = matches!(cmd, Command::Resume { .. });
                {
                    let mut p = t.progress.lock();
                    p.policy.queued = false;
                    if resume {
                        ensure!(p.active.is_none(), "already running");
                        p.error = None;
                        if self.download_slots.load(Ordering::Relaxed) == 0 {
                            p.active = Some(t.removed.child_token());
                        } else {
                            p.policy.queued = true;
                        }
                    } else if let Some(token) = p.active.take() {
                        token.cancel();
                    }
                }
                t.notify_state_change();
                self.events
                    .push(id, if resume { "resumed" } else { "paused" }, json!({}));
                if resume {
                    self.launch(&t);
                }
                self.save(&t, false)?;
                self.schedule(false)?;
                json!({})
            }
            Command::Critical {
                id,
                start,
                end,
                enabled,
            } => {
                let _guard = self.mutations.lock().await;
                let t = self.torrent(id)?;
                ensure!(
                    start <= end && end < t.store.layout.count(),
                    "invalid piece range"
                );
                {
                    let mut p = t.progress.lock();
                    selection::replace(
                        &mut p.picker.critical,
                        selection::Span {
                            start,
                            end,
                            priority: enabled.unwrap_or(true).then_some(1),
                        },
                    )?;
                    p.picker.critical.retain(|s| s.priority.is_some());
                }
                t.work.notify_waiters();
                json!({})
            }
            Command::Select { id, .. }
            | Command::SelectPieces { id, .. }
            | Command::DeselectPieces { id, .. } => {
                let _guard = self.mutations.lock().await;
                let t = self.torrent(id)?;
                {
                    let mut p = t.progress.lock();
                    let before = p.finished();
                    let layout = &t.store.layout;
                    let selected = match cmd {
                        Command::Select { files, .. } => {
                            ensure!(
                                files.iter().all(|&i| i < layout.files.len()),
                                "invalid file index"
                            );
                            p.spans.clear();
                            p.picker.critical.clear();
                            Some(files)
                        }
                        Command::SelectPieces { start, end, .. }
                        | Command::DeselectPieces { start, end, .. } => {
                            ensure!(start <= end && end < layout.count(), "invalid piece range");
                            let priority = match cmd {
                                Command::SelectPieces { priority, .. } => {
                                    Some(priority.unwrap_or(0))
                                }
                                _ => None,
                            };
                            selection::replace(
                                &mut p.spans,
                                selection::Span {
                                    start,
                                    end,
                                    priority,
                                },
                            )?;
                            p.selected.clone()
                        }
                        _ => unreachable!(),
                    };
                    p.picker.ahead.clear();
                    p.select(layout, selected)?;
                    self.events
                        .push(id, "selection_changed", json!({"finished":p.finished()}));
                    if !before && p.finished() {
                        self.events.push(
                            id,
                            "done",
                            json!({"progress_bytes":p.bytes,"remaining_bytes":0}),
                        );
                    }
                }
                t.notify_state_change();
                t.work.notify_waiters();
                self.save(&t, false)?;
                json!({})
            }
        };
        Ok(serde_json::to_vec(&value)?)
    }
}
