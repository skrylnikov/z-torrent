use super::*;
use axum::Extension;
use serde::{Deserialize, Serialize};
use std::{num::NonZeroU32, path::Path as FsPath, sync::Mutex};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Settings {
    pub port: u16,
    pub dht: bool,
    #[serde(default)]
    pub catalog_mib: u32,
    pub trackers: bool,
    pub utp: bool,
    #[serde(default)]
    pub utp_fast_start: bool,
    #[serde(default = "webrtc_default")]
    pub webrtc: bool,
    pub pex: bool,
    pub web_seeds: bool,
    pub auto_forward: bool,
    pub download: u32,
    pub upload: u32,
    pub folder: String,
    pub accent: String,
}
fn webrtc_default() -> bool {
    true
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            port: 51413,
            dht: true,
            catalog_mib: 0,
            trackers: true,
            utp: true,
            utp_fast_start: false,
            webrtc: webrtc_default(),
            pex: true,
            web_seeds: false,
            auto_forward: false,
            download: 0,
            upload: 0,
            folder: String::new(),
            accent: "#0876e2".into(),
        }
    }
}
impl Settings {
    pub fn load(root: &FsPath) -> anyhow::Result<Self> {
        let path = root.join("settings.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    fn directory(&self, root: &FsPath) -> anyhow::Result<PathBuf> {
        let dir = root.join("downloads").canonicalize()?;
        anyhow::ensure!(
            self.folder.len() <= 150
                && self
                    .folder
                    .chars()
                    .all(|c| c.is_alphanumeric() || " _-".contains(c)),
            tr!(
                "Введите имя подпапки без точек и разделителей",
                "Enter a subfolder name without dots or separators"
            )
        );
        if self.folder.is_empty() {
            return Ok(dir);
        }
        let target = dir.join(&self.folder);
        if !target.try_exists()? {
            fs::create_dir(&target)?;
        }
        anyhow::ensure!(
            target.canonicalize()? == target && target.is_dir(),
            tr!("Недоступная папка", "Folder unavailable")
        );
        Ok(target)
    }
    pub fn apply(&self, root: &FsPath, client: &Client) -> anyhow::Result<()> {
        anyhow::ensure!(
            matches!(self.catalog_mib, 0 | 4 | 16 | 64)
                && self.port >= 1024
                && self.port
                    != env::var("ZT_BIND")
                        .ok()
                        .and_then(|v| v.rsplit_once(':')?.1.parse().ok())
                        .unwrap_or(8080)
                && [self.download, self.upload]
                    .iter()
                    .all(|&v| v == 0 || (16..=102400).contains(&v)),
            tr!("Проверьте порт и лимиты", "Check port and limits")
        );
        anyhow::ensure!(
            self.accent.len() == 7
                && self.accent.starts_with('#')
                && self.accent[1..].bytes().all(|b| b.is_ascii_hexdigit()),
            tr!("Неверный цвет", "Invalid color")
        );
        client.set_download_dir(self.directory(root)?)?;
        client.set_limits(
            NonZeroU32::new(self.download * 1024),
            NonZeroU32::new(self.upload * 1024),
        )
    }
}
pub struct Config {
    pub player: Arc<extensions::manager::media::Player>,
    pub extensions: Arc<tokio::sync::Mutex<extensions::manager::Manager>>,
    pub root: PathBuf,
    pub current: Mutex<Settings>,
    pub running: Settings,
    pub forwarding: ports::Forwarding,
}
impl Config {
    pub fn new(client: &Arc<Client>, root: PathBuf, p: Settings) -> Self {
        let manager = extensions::manager::Manager::new(&root);
        Self {
            player: manager.player.clone(),
            extensions: Arc::new(tokio::sync::Mutex::new(manager)),
            root,
            current: Mutex::new(p.clone()),
            forwarding: ports::Forwarding::start(client, p.auto_forward, p.utp),
            running: p,
        }
    }
}
pub async fn get_settings(
    State(client): Session,
    Extension(config): Extension<Arc<Config>>,
) -> Json<Value> {
    let net = config.forwarding.snapshot(&client, Default::default());
    let p = config.current.lock().unwrap();
    Json(
        json!({"prefs":*p,"running":config.running,"dir":config.root.join("downloads"),"network":[net.status(0,crate::russian()),net.status(1,crate::russian())]}),
    )
}
pub async fn save(
    State(client): Session,
    Extension(config): Extension<Arc<Config>>,
    Json(p): Json<Settings>,
) -> Result<StatusCode, Failure> {
    let mut old = config.current.lock().unwrap();
    let result = (|| -> anyhow::Result<()> {
        let tmp = config.root.join("settings.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&p)?)?;
        p.apply(&config.root, &client)?;
        if let Err(e) = fs::rename(tmp, config.root.join("settings.json")) {
            old.apply(&config.root, &client)?;
            return Err(e.into());
        }
        *old = p;
        Ok(())
    })();
    result.map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn probe(
    State(client): Session,
    Extension(config): Extension<Arc<Config>>,
) -> Json<Value> {
    let port = client.local_addr().port();
    let check = ports::check_tcp(port).await;
    let net = config.forwarding.snapshot(&client, check);
    Json(json!([
        check.target(port, crate::russian()),
        net.result(crate::russian())
    ]))
}
