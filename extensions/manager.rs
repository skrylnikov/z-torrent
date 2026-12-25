//! Shared installer and process lifecycle for the native and web settings panels.
use super::{Client, Error, Host, bridge, legacy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    time::timeout,
};

#[path = "automation.rs"]
pub mod automation;
use automation::{Automation, Options, Rule};
#[path = "media.rs"]
pub mod media;
#[path = "sdk/src/panel.rs"]
pub mod panel;
#[path = "sdk/src/sidebar.rs"]
pub mod sidebar;

#[derive(Clone, PartialEq, Serialize)]
pub struct Slot {
    pub package: String,
    pub section: sidebar::Section,
}

#[derive(Serialize, Default)]
pub struct Reply {
    pub page: usize,
    pub more: bool,
    pub tracks: Vec<media::Track>,
    pub password: Option<String>,
    pub panel: Option<panel::Panel>,
}

const HOST: &str = if cfg!(windows) {
    "ztorrent-extension-host.exe"
} else {
    "ztorrent-extension-host"
};
const TRANSMISSION: &str = "transmission.zext";
const LIMIT: usize = 32 << 20;
const RELEASE: &str = "https://github.com/skrylnikov/z-torrent/releases/download/extensions-v0.1.0";

#[derive(Serialize, Deserialize, Clone, Default)]
struct Installed {
    runtime: Option<String>,
    packages: BTreeMap<String, Package>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Package {
    #[serde(default)]
    options: Options,
    digest: String,
    route: String,
    password: String,
    port: u16,
    writable: bool,
    delete: bool,
    enabled: bool,
    #[serde(default)]
    panel: bool,
    #[serde(default)]
    media: bool,
    #[serde(default)]
    file_types: bool,
    #[serde(default)]
    automation: Option<Automation>,
    #[serde(default)]
    sidebar: Vec<sidebar::Section>,
    permissions: Vec<String>,
}

#[derive(Deserialize)]
struct Manifest {
    transport: String,
    id: String,
    route: String,
    #[serde(default)]
    panel: bool,
    #[serde(default)]
    media: bool,
    #[serde(default)]
    file_types: bool,
    #[serde(default)]
    automation: Option<Automation>,
    #[serde(default)]
    sidebar: Vec<sidebar::Section>,
    permissions: Vec<String>,
}

#[derive(Serialize, Clone, Default, PartialEq)]
pub struct View {
    pub external: bool,
    pub runtime: bool,
    pub packages: Vec<Entry>,
    pub sidebar: Vec<Slot>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, PartialEq)]
pub struct Entry {
    pub automation: Option<Automation>,
    pub options: Options,
    pub id: String,
    pub route: String,
    pub port: u16,
    pub writable: bool,
    pub delete: bool,
    pub enabled: bool,
    pub running: bool,
    pub media: bool,
    pub panel: bool,
    pub can_write: bool,
    pub can_delete: bool,
    pub error: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Panel {
        id: String,
        language: String,
        #[serde(default)]
        page: usize,
        #[serde(default)]
        kind: media::Kind,
        #[serde(default)]
        section: Option<String>,
    },
    InstallRuntime,
    RemoveRuntime,
    InstallTransmission,
    InstallMediaPlayer,
    InstallDiskAnalyzer,
    InstallRatioMonitor,
    InstallTorrentDashboard,
    InstallAutoCleaner,
    InstallWatchFolder,
    Cleaner {
        id: String,
        rule: Rule,
        automatic: bool,
        confirmed: bool,
    },
    WatchInbox {
        id: String,
        active: bool,
    },
    // The local path picker is exclusive to Desktop. Server can only select its inbox.
    #[allow(dead_code)]
    #[serde(skip)]
    WatchPath {
        id: String,
        folder: Option<PathBuf>,
    },
    #[serde(skip)]
    Import(Vec<u8>),
    Enable {
        id: String,
    },
    Disable {
        id: String,
    },
    Remove {
        id: String,
    },
    Password {
        id: String,
    },
    Configure {
        id: String,
        port: u16,
        writable: bool,
        delete: bool,
    },
}

struct PanelWorker {
    digest: String,
    child: Child,
}

impl PanelWorker {
    async fn request(&mut self, input: &[u8]) -> Result<panel::Panel, Error> {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_u32(input.len() as u32).await?;
        stdin.write_all(input).await?;
        stdin.flush().await?;
        let stdout = self.child.stdout.as_mut().unwrap();
        let size = stdout.read_u32().await? as usize;
        if size > 32768 {
            return Err(Error::msg("Panel response too large"));
        }
        let mut reply = vec![0; size];
        stdout.read_exact(&mut reply).await?;
        Ok(serde_json::from_slice(&reply)?)
    }
}

pub struct Manager {
    worker: Option<PanelWorker>,
    pub player: media::Player,
    dir: PathBuf,
    installed: Installed,
    active: BTreeMap<String, Host>,
    failures: BTreeMap<String, String>,
    external: bool,
    error: Option<String>,
}

// Aggregate verified bytes without disclosing file names or walking the filesystem.
fn file_types(client: &Client) -> BTreeMap<String, u64> {
    let mut totals = BTreeMap::new();
    for torrent in client.torrents() {
        let (Ok(files), Ok(activity)) = (torrent.files(), torrent.activity()) else {
            continue;
        };
        for (file, n) in files.iter().zip(activity.verified_bytes) {
            if n == 0 {
                continue;
            }
            let mut ext = file
                .path
                .extension()
                .and_then(|s| s.to_str())
                .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if totals.len() >= 1024 && !totals.contains_key(&ext) {
                ext.clear();
            }
            *totals.entry(ext).or_default() += n as u64;
        }
    }
    totals
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn verify(path: &Path, expected: &str) -> Result<(), Error> {
    let stat = path.symlink_metadata()?;
    if !stat.is_file() || stat.len() > LIMIT as u64 || digest(&fs::read(path)?) != expected {
        return Err(Error::msg("Missing or modified extension file"));
    }
    Ok(())
}

fn write(path: &Path, bytes: &[u8], executable: bool) -> Result<(), Error> {
    let mut random = [0; 12];
    getrandom::fill(&mut random)?;
    let tmp = path.with_extension(digest(&random));
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(if executable { 0o700 } else { 0o600 });
    }
    #[cfg(not(unix))]
    let _ = executable;
    let mut file = opts.create_new(true).write(true).open(&tmp)?;
    let result = (|| -> Result<(), Error> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

async fn fetch(name: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let response = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(60))
        .build()?
        .get(format!("{RELEASE}/{name}"))
        .send()
        .await?
        .error_for_status()?;
    bounded_body(response, limit).await
}

async fn bounded_body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if data.len() + chunk.len() > limit {
            return Err(Error::msg("Extension download too large"));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

// Only application-controlled paths or the fixed release are native code sources.
fn local_asset(name: &str) -> Result<Option<PathBuf>, Error> {
    let mut dirs = vec![
        env::current_exe()?
            .parent()
            .unwrap()
            .join("extension-assets"),
    ];
    if cfg!(debug_assertions) {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../extensions/target/release"));
    }
    for dir in dirs {
        let path = dir.join(name);
        if path.is_file() && path.metadata()?.len() <= LIMIT as u64 {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

async fn asset(name: &str) -> Result<Vec<u8>, Error> {
    if let Some(path) = local_asset(name)? {
        return Ok(fs::read(path)?);
    }
    let file = if name == HOST {
        format!("{HOST}-{}-{}", env::consts::OS, env::consts::ARCH)
    } else {
        name.into()
    };
    let sums = String::from_utf8(fetch("SHA256SUMS", 16384).await?)?;
    let bytes = fetch(&file, LIMIT).await?;
    if !sums
        .lines()
        .any(|line| line == format!("{}  {file}", digest(&bytes)))
    {
        return Err(Error::msg("Unexpected release checksum"));
    }
    Ok(bytes)
}

impl Manager {
    pub fn new(root: &Path) -> Self {
        let dir = root.join("extensions");
        let external = env::var_os("ZT_EXTENSION_HOST").is_some();
        let mut manager = Self {
            worker: None,
            player: media::Player::default(),
            dir,
            installed: Installed::default(),
            active: BTreeMap::new(),
            failures: BTreeMap::new(),
            external,
            error: None,
        };
        let path = manager.dir.join("manager.json");
        if !external && path.exists() {
            match fs::read(path)
                .map_err(Error::from)
                .and_then(|b| Ok(serde_json::from_slice::<Installed>(&b)?))
            {
                Ok(mut state) => {
                    for (id, p) in state.packages.iter_mut().filter(|(_, p)| p.panel) {
                        // Only upgrade the original built-in declarations cached before dedicated icons existed.
                        for section in &mut p.sidebar {
                            use sidebar::Icon::*;
                            section.icon = match (id.as_str(), section.id.as_str(), section.icon) {
                                ("dev.ztorrent.cleaner", "cleaner", List) => BrushCleaning,
                                ("dev.ztorrent.dashboard", "dashboard", Chart) => LayoutDashboard,
                                ("dev.ztorrent.disk", "disk", Folder) => ChartPie,
                                ("dev.ztorrent.ratio", "ratio", Chart) => TrendingUp,
                                ("dev.ztorrent.watch", "watch", Folder) => FolderInput,
                                (_, _, icon) => icon,
                            };
                        }
                        p.port = 0;
                        p.password.clear();
                    }
                    manager.installed = state;
                }
                Err(e) => manager.error = Some(e.to_string()),
            }
        }
        manager
    }

    fn running(&self, id: &str, p: &Package) -> bool {
        if p.panel {
            p.enabled && !self.failures.contains_key(id)
        } else {
            self.active.get(id).is_some_and(|h| !h.0.is_finished())
        }
    }

    pub fn sidebar(&self) -> Vec<Slot> {
        self.installed
            .packages
            .iter()
            .filter(|(id, p)| self.running(id, p))
            .flat_map(|(id, p)| {
                p.sidebar.iter().map(move |section| Slot {
                    package: id.clone(),
                    section: section.clone(),
                })
            })
            .collect()
    }

    pub fn view(&self) -> View {
        let packages = self
            .installed
            .packages
            .iter()
            .map(|(id, p)| {
                let running = self.running(id, p);
                Entry {
                    id: id.clone(),
                    automation: p.automation,
                    options: p.options.clone(),
                    route: p.route.clone(),
                    port: p.port,
                    writable: p.writable,
                    delete: p.delete,
                    running,
                    media: p.media,
                    panel: p.panel,
                    enabled: p.enabled,
                    can_write: p.permissions.iter().any(|s| s == "torrents.write"),
                    can_delete: p.permissions.iter().any(|s| s == "files.delete"),
                    error: self
                        .failures
                        .get(id)
                        .cloned()
                        .or_else(|| p.options.warning.clone())
                        .or_else(|| (p.enabled && !running).then(|| "Host stopped".into())),
                }
            })
            .collect();
        View {
            external: self.external,
            runtime: self.installed.runtime.is_some(),
            packages,
            sidebar: self.sidebar(),
            error: self.error.clone(),
        }
    }

    pub async fn restore(&mut self, client: &Arc<Client>) {
        if self.external {
            if let Some(host) = legacy(client) {
                self.active.insert("legacy".into(), host);
            }
            return;
        }
        let panel_runtime = std::sync::OnceLock::new();
        for (id, p) in &self.installed.packages {
            if !p.enabled {
                continue;
            }
            if p.panel {
                let runtime = panel_runtime.get_or_init(|| {
                    self.runtime_for(true)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                });
                let check = runtime.clone().and_then(|_| {
                    self.package_path(p)
                        .and_then(|path| verify(&path, &p.digest))
                        .map_err(|e| e.to_string())
                });
                if let Err(message) = check {
                    self.failures.insert(id.clone(), message);
                }
                continue;
            }
            match self.launch(client, p).await {
                Ok(None) => (),
                Ok(Some(host)) => {
                    self.active.insert(id.clone(), host);
                }
                Err(e) => {
                    self.failures.insert(id.clone(), e.to_string());
                }
            }
        }
    }

    fn runtime(&self) -> Result<Command, Error> {
        self.runtime_for(false)
    }

    fn runtime_for(&self, panel: bool) -> Result<Command, Error> {
        let path = self.dir.join(HOST);
        verify(
            &path,
            self.installed
                .runtime
                .as_deref()
                .ok_or_else(|| Error::msg("Install runtime first"))?,
        )?;
        // Bundled builds can run IPC panels even if an older HTTP-only host was installed.
        let path = if panel {
            local_asset(HOST)?.unwrap_or(path)
        } else {
            path
        };
        let mut command = Command::new(path);
        command.env_clear().kill_on_drop(true);
        if let Some(root) = env::var_os("SYSTEMROOT") {
            command.env("SYSTEMROOT", root);
        }
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        Ok(command)
    }

    fn package_path(&self, p: &Package) -> Result<PathBuf, Error> {
        if p.digest.len() != 64 || !p.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::msg("Invalid package digest"));
        }
        Ok(self.dir.join(format!("{}.zext", p.digest)))
    }

    async fn launch(&self, client: &Arc<Client>, p: &Package) -> Result<Option<Host>, Error> {
        let path = self.package_path(p)?;
        verify(&path, &p.digest)?;
        if p.panel {
            self.runtime_for(true)?;
            return Ok(None);
        }
        let mut child = self
            .runtime()?
            .env("ZT_EXTENSION_PACKAGE", path)
            .env("ZT_MANAGED", "1")
            .env("ZT_EXTENSION_PASSWORD", &p.password)
            .env("ZT_EXTENSION_BIND", format!("127.0.0.1:{}", p.port))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let ready = timeout(
            Duration::from_secs(10),
            child.stdout.as_mut().unwrap().read_u8(),
        )
        .await?;
        if !matches!(ready, Ok(127)) {
            return Err(Error::msg(format!(
                "Host failed to start on port {}",
                p.port
            )));
        }
        Ok(Some(bridge(
            client,
            child,
            p.writable,
            p.delete,
            super::download_slots(),
        )))
    }

    fn commit(&mut self, next: Installed) -> Result<(), Error> {
        write(
            &self.dir.join("manager.json"),
            &serde_json::to_vec_pretty(&next)?,
            false,
        )?;
        self.installed = next;
        Ok(())
    }

    async fn install_runtime(&mut self) -> Result<(), Error> {
        if self.installed.runtime.is_some() {
            return self.runtime().map(|_| ());
        }
        let bytes = asset(HOST).await?;
        write(&self.dir.join(HOST), &bytes, true)?;
        self.commit(Installed {
            runtime: Some(digest(&bytes)),
            ..self.installed.clone()
        })
    }

    async fn install_package(&mut self, bytes: Vec<u8>) -> Result<(), Error> {
        if bytes.is_empty() || bytes.len() > 10 << 20 {
            return Err(Error::msg("Expected a .zext file up to 10 MiB"));
        }
        self.install_runtime().await?;
        let hash = digest(&bytes);
        let path = self.dir.join(format!("{hash}.zext"));
        if self.installed.packages.values().any(|p| p.digest == hash) {
            return Err(Error::msg("Already installed"));
        }
        write(&path, &bytes, false)?;
        let result = async {
            let info = timeout(
                Duration::from_secs(10),
                self.runtime()?
                    .arg("--inspect")
                    .env("ZT_EXTENSION_PACKAGE", &path)
                    .output(),
            )
            .await??;
            if !info.status.success() {
                return Err(Error::msg("Invalid or incompatible .zext package"));
            }
            let m: Manifest = serde_json::from_slice(&info.stdout)?;
            if !sidebar::valid(&m.sidebar, m.panel, m.media) {
                return Err(Error::msg("Invalid sidebar declaration"));
            }
            if (m.media || m.file_types || m.automation.is_some()) && !m.panel {
                return Err(Error::msg("Media and file types require a panel"));
            }
            if m.panel && (m.transport != "json" || m.permissions != ["torrents.read"]) {
                return Err(Error::msg("Panels require read-only JSON transport"));
            }
            if m.id.is_empty()
                || m.id.len() > 96
                || !m
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            {
                return Err(Error::msg("Invalid package ID"));
            }
            let mut next = self.installed.clone();
            if next.packages.contains_key(&m.id) {
                return Err(Error::msg("Already installed"));
            }
            let port = if m.panel {
                0
            } else {
                (9091..=65535)
                    .find(|port| next.packages.values().all(|p| p.port != *port))
                    .ok_or_else(|| Error::msg("No free port"))?
            };
            let password = if m.panel {
                String::new()
            } else {
                let mut secret = [0; 32];
                getrandom::fill(&mut secret)?;
                digest(&secret)
            };
            next.packages.insert(
                m.id,
                Package {
                    options: Options::default(),
                    automation: m.automation,
                    digest: hash,
                    route: m.route,
                    password,
                    port,
                    writable: false,
                    delete: false,
                    enabled: false,
                    sidebar: m.sidebar,
                    media: m.media,
                    file_types: m.file_types,
                    panel: m.panel,
                    permissions: m.permissions,
                },
            );
            self.commit(next)
        }
        .await;
        if result.is_err() {
            let _ = fs::remove_file(path);
        }
        result
    }

    pub async fn apply(&mut self, client: &Arc<Client>, action: Action) -> Result<Reply, Error> {
        if self.external || self.error.is_some() {
            return Err(Error::msg(
                "Extension configuration is externally managed or unreadable",
            ));
        }
        fs::create_dir_all(&self.dir)?;
        let mut next = self.installed.clone();
        let get = |id: &str| {
            self.installed
                .packages
                .get(id)
                .ok_or_else(|| Error::msg("Unknown extension"))
        };
        match action {
            Action::Panel {
                id,
                language,
                page,
                kind,
                section,
            } => {
                let p = get(&id)?;
                if !p.panel
                    || !p.enabled
                    || !self.running(&id, p)
                    || !matches!(language.as_str(), "ru" | "en")
                {
                    return Err(Error::msg("Panel unavailable"));
                }
                let catalog = match &section {
                    None => p.media.then_some(kind),
                    Some(key) => {
                        let slot = p
                            .sidebar
                            .iter()
                            .find(|s| &s.id == key)
                            .ok_or_else(|| Error::msg("Unknown section"))?;
                        match slot.view {
                            sidebar::Layout::Video => Some(media::Kind::Video),
                            sidebar::Layout::Audio => Some(media::Kind::Audio),
                            sidebar::Layout::Panel => None,
                        }
                    }
                };
                let (files, more) = if let Some(kind) = catalog {
                    media::catalog(client, page, kind)
                } else {
                    (Vec::new(), false)
                };
                let input = serde_json::to_vec(&serde_json::json!({
                    "file_types":p.file_types.then(||file_types(client)),
                    "automation":&p.options,
                    "torrents":self.snapshot(client,p),
                    "directory":client.download_directory().to_string_lossy(),
                    "writable":false,"slots":super::download_slots(),
                    "request":{"method":"ui.panel","language":language,"section":section,"page":page,"media":media::metadata(&files)}
                }))?;
                if input.len() > super::MAX {
                    return Err(Error::msg("Panel input too large"));
                }
                // Manager serializes requests. Never reuse a pipe after cancellation or timeout.
                let mut worker = match self.worker.take() {
                    Some(worker) if worker.digest == p.digest => worker,
                    _ => {
                        let path = self.package_path(p)?;
                        verify(&path, &p.digest)?;
                        let child = self
                            .runtime_for(true)?
                            .arg("--panel")
                            .env("ZT_EXTENSION_PACKAGE", path)
                            .stdin(Stdio::piped())
                            .stdout(Stdio::piped())
                            .spawn()?;
                        PanelWorker {
                            digest: p.digest.clone(),
                            child,
                        }
                    }
                };
                let panel = timeout(Duration::from_secs(3), worker.request(&input)).await??;
                self.worker = Some(worker);
                if !panel.valid() {
                    return Err(Error::msg("Invalid panel"));
                }
                return Ok(Reply {
                    page,
                    more,
                    tracks: self.player.issue(&id, &panel, &files)?,
                    panel: Some(panel),
                    password: None,
                });
            }
            Action::InstallTorrentDashboard => {
                self.install_package(asset("torrent-dashboard.zext").await?)
                    .await?
            }
            Action::InstallAutoCleaner => {
                self.install_package(asset("auto-cleaner.zext").await?)
                    .await?
            }
            Action::InstallWatchFolder => {
                self.install_package(asset("watch-folder.zext").await?)
                    .await?
            }
            Action::Cleaner {
                id,
                rule,
                automatic,
                confirmed,
            } => {
                let p = get(&id)?;
                if p.automation != Some(Automation::Cleaner)
                    || !rule.valid()
                    || (rule.files && !confirmed)
                    || (automatic && !p.enabled)
                {
                    return Err(Error::msg(
                        "Invalid cleanup settings or missing confirmation",
                    ));
                }
                let options = &mut next.packages.get_mut(&id).unwrap().options;
                options.automatic = automatic;
                options.rule = rule;
                options.warning = None;
                self.commit(next)?;
            }
            Action::WatchInbox { id, active } => {
                if get(&id)?.automation != Some(Automation::Watch) {
                    return Err(Error::msg("Expected a watch folder"));
                }
                let folder = if active {
                    let root = self.dir.parent().unwrap().canonicalize()?;
                    let dir = root.join("watch");
                    if !dir.try_exists()? {
                        fs::create_dir(&dir)?;
                    }
                    if dir.canonicalize()? != dir || !dir.is_dir() {
                        return Err(Error::msg("Invalid inbox"));
                    }
                    Some(dir)
                } else {
                    None
                };
                next.packages.get_mut(&id).unwrap().options = Options {
                    folder,
                    ..Options::default()
                };
                self.commit(next)?;
            }
            Action::WatchPath { id, folder } => {
                if get(&id)?.automation != Some(Automation::Watch) {
                    return Err(Error::msg("Expected a watch folder"));
                }
                let folder = folder.map(fs::canonicalize).transpose()?;
                if folder
                    .as_ref()
                    .is_some_and(|p| !p.is_dir() || p.parent().is_none())
                {
                    return Err(Error::msg("Invalid folder"));
                }
                next.packages.get_mut(&id).unwrap().options = Options {
                    folder,
                    ..Options::default()
                };
                self.commit(next)?;
            }
            Action::InstallRuntime => self.install_runtime().await?,
            Action::InstallTransmission => self.install_package(asset(TRANSMISSION).await?).await?,
            Action::InstallDiskAnalyzer => {
                self.install_package(asset("disk-analyzer.zext").await?)
                    .await?
            }
            Action::InstallRatioMonitor => {
                self.install_package(asset("ratio-monitor.zext").await?)
                    .await?
            }
            Action::InstallMediaPlayer => {
                self.install_package(asset("media-player.zext").await?)
                    .await?
            }
            Action::Import(bytes) => self.install_package(bytes).await?,
            Action::Password { id } => {
                if get(&id)?.panel {
                    return Err(Error::msg("Panels have no password"));
                }
                return Ok(Reply {
                    password: Some(get(&id)?.password.clone()),
                    ..Reply::default()
                });
            }
            Action::RemoveRuntime => {
                if !next.packages.is_empty() {
                    return Err(Error::msg("Remove extensions first"));
                }
                if next.runtime.take().is_some() {
                    self.commit(next)?;
                    fs::remove_file(self.dir.join(HOST))?
                }
            }
            Action::Enable { id } => {
                let p = get(&id)?;
                if self.running(&id, p) {
                    return Ok(Reply::default());
                }
                let host = self.launch(client, p).await?;
                next.packages.get_mut(&id).unwrap().enabled = true;
                self.commit(next)?;
                if let Some(host) = host {
                    self.active.insert(id.clone(), host);
                }
                self.failures.remove(&id);
            }
            Action::Disable { id } => {
                let digest = get(&id)?.digest.clone();
                let p = next.packages.get_mut(&id).unwrap();
                p.enabled = false;
                p.options.automatic = false;
                p.options.warning = None;
                self.commit(next)?;
                if self.worker.as_ref().is_some_and(|w| w.digest == digest) {
                    self.worker = None;
                }
                self.player.revoke(&id);
                if let Some(host) = self.active.remove(&id) {
                    host.shutdown().await
                }
                self.failures.remove(&id);
            }
            Action::Configure {
                id,
                port,
                writable,
                delete,
            } => {
                let p = get(&id)?;
                if p.enabled
                    || p.panel
                    || port < 1024
                    || next
                        .packages
                        .iter()
                        .any(|(key, p)| key != &id && p.port == port)
                    || (writable && !p.permissions.iter().any(|s| s == "torrents.write"))
                    || (delete && (!writable || !p.permissions.iter().any(|s| s == "files.delete")))
                {
                    return Err(Error::msg("Disable first and check permissions and port"));
                }
                let p = next.packages.get_mut(&id).unwrap();
                p.port = port;
                p.writable = writable;
                p.delete = delete;
                self.commit(next)?;
            }
            Action::Remove { id } => {
                let p = get(&id)?;
                if p.enabled {
                    return Err(Error::msg("Disable first"));
                }
                let path = self.package_path(p)?;
                next.packages.remove(&id);
                self.commit(next)?;
                if path.try_exists()? {
                    fs::remove_file(path)?;
                }
            }
        }
        Ok(Reply::default())
    }

    pub async fn shutdown(&mut self) {
        self.worker = None;
        self.player = media::Player::default();
        for (_, host) in std::mem::take(&mut self.active) {
            host.shutdown().await
        }
    }
}
