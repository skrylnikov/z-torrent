//! Shared installer and process lifecycle for the native and web settings panels.
use crate::{Host, bridge};
use ztorrent_rust::{Client, Error};
mod assets;
mod packages;
mod runtime;
mod state;
use assets::{HOST, asset, digest, verify, write};
use runtime::PanelWorker;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::time::timeout;
pub mod automation;
use automation::{Automation, Options, Rule};
pub mod media;
pub use ztorrent_extension_sdk::{panel, sidebar};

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

#[derive(Serialize, Clone, Default, PartialEq)]
pub struct View {
    pub catalog: &'static [crate::CatalogItem],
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
    Install {
        id: String,
    },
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

pub struct Manager {
    worker: Option<PanelWorker>,
    pub player: Arc<media::Player>,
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

impl Manager {
    pub async fn restore(&mut self, client: &Arc<Client>) {
        if self.external {
            if let Some(host) = bridge::legacy(client) {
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
            Action::Install { id } => {
                let item = crate::catalog()
                    .iter()
                    .find(|item| item.id == id)
                    .ok_or_else(|| Error::msg("Unknown extension"))?;
                self.install_package(asset(&format!("{}.zext", item.package)).await?)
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
        self.player.clear();
        for (_, host) in std::mem::take(&mut self.active) {
            host.shutdown().await
        }
    }
}
