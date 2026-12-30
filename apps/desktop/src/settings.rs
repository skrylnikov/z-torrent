use serde::{Deserialize, Serialize};
use std::{
    fs,
    num::NonZeroU32,
    path::{Path, PathBuf},
};
use ztorrent_rust::{Client, Error};

pub const COLORS: [u32; 7] = [
    0x0876e2, 0x6454d6, 0xa53cc2, 0xd73171, 0xcc5322, 0x138153, 0x526071,
];
pub const RATES: [u32; 14] = [
    0, 16, 32, 64, 128, 256, 512, 1024, 2048, 5120, 10240, 20480, 51200, 102400,
];

pub fn default_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap()
        .join("Z-Torrent")
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    System,
    En,
    Ru,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub accent: u32,
    pub downloads: PathBuf,
    pub roots: Vec<PathBuf>,
    pub download: u32,
    pub upload: u32,
    pub dht: bool,
    #[serde(default)]
    pub catalog_mib: u32,
    pub trackers: bool,
    pub utp: bool,
    pub utp_fast_start: bool,
    pub webrtc: bool,
    pub port: u16,
    pub auto_forward: bool,
    pub pex: bool,
    pub web_seeds: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::System,
            accent: COLORS[0],
            downloads: default_dir(),
            roots: vec![],
            download: 0,
            upload: 0,
            dht: true,
            catalog_mib: 0,
            trackers: true,
            utp: true,
            utp_fast_start: false,
            webrtc: true,
            port: 63179,
            auto_forward: false,
            pex: true,
            web_seeds: false,
        }
    }
}
impl Settings {
    pub fn load(root: &Path) -> Result<Self, Error> {
        let path = root.join("settings.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let settings: Self = serde_json::from_slice(&fs::read(path)?)?;
        if !RATES.contains(&settings.download) || !RATES.contains(&settings.upload) {
            return Err(Error::msg(tr!(
                "Некорректный лимит скорости",
                "Invalid speed limit"
            )));
        }
        if settings.port < 1024 {
            return Err(Error::msg(tr!(
                "Некорректный входящий порт",
                "Invalid listening port"
            )));
        }
        Ok(settings)
    }

    pub fn save(&self, root: &Path) -> Result<(), Error> {
        let tmp = root.join("settings.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, root.join("settings.json"))?;
        Ok(())
    }

    pub fn choose(&mut self, path: &Path, root: &Path) -> Result<(), Error> {
        let path = path.canonicalize()?;
        let root = root.canonicalize()?;
        if !path.is_dir() || path.starts_with(&root) || root.starts_with(&path) {
            return Err(Error::msg(tr!(
                "Выберите папку вне каталога данных приложения",
                "Choose a folder outside the app data directory"
            )));
        }
        if !self.roots.contains(&path) {
            self.roots.push(path.clone())
        }
        self.downloads = path;
        Ok(())
    }

    pub fn apply_limits(&self, client: &Client) -> Result<(), Error> {
        client.set_limits(
            NonZeroU32::new(self.download * 1024),
            NonZeroU32::new(self.upload * 1024),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn restore_across_directories() -> Result<(), Error> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let state = root.join("config");
        let second = root.join("second");
        fs::create_dir(&state)?;
        fs::create_dir(&second)?;
        let local = |name: &str| {
            Client::builder()
                .download_dir(root.join(name))
                .listen(([127, 0, 0, 1], 0).into())
                .dht(false)
                .trackers(false)
        };
        let source = local("source").build().await?;
        let open = |roots| {
            local("first")
                .download_roots(roots)
                .state_dir(state.join("resume"))
                .build()
        };
        let client = open(vec![]).await?;
        let mut prefs = Settings::default();
        assert!(prefs.choose(&state, &state).is_err());
        assert!(prefs.choose(&root, &state).is_err());
        for name in ["one", "two"] {
            fs::write(root.join("source").join(name), name)?;
            let seed = source.seed(name).await?;
            if name == "two" {
                prefs.choose(&second, &state)?;
                prefs.download = 128;
                prefs.accent = COLORS[2];
                prefs.save(&state)?;
                client.set_download_dir(&prefs.downloads)?;
                prefs.apply_limits(&client)?;
            }
            let job = client.add(seed.metainfo()?.as_slice()).await?;
            job.add_peer(source.local_addr()).await?;
            tokio::time::timeout(std::time::Duration::from_secs(8), job.wait()).await??;
        }
        client.close().await;
        source.close().await;
        let open = |roots| {
            local("first")
                .download_roots(roots)
                .state_dir(state.join("resume"))
                .build_sqlite()
        };
        assert!(open(vec![]).await.is_err());
        let saved = Settings::load(&state)?;
        assert_eq!((saved.accent, saved.download), (COLORS[2], 128));
        let client = open(saved.roots).await?;
        assert_eq!(client.torrents().len(), 2);
        assert!(state.join("resume/session.db").is_file());
        assert!(
            client
                .torrents()
                .iter()
                .all(|t| t.status().unwrap().finished)
        );
        assert_eq!(fs::read(root.join("first/one"))?, b"one");
        assert_eq!(fs::read(second.join("two"))?, b"two");
        assert!(!root.join("first/two").exists());
        client.torrents()[0].remove().await?;
        client.close().await;
        let client = open(Settings::load(&state)?.roots).await?;
        assert_eq!(client.torrents().len(), 1);
        client.close().await;
        Ok(())
    }
}

#[test]
fn language_preference_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("settings.json"), "{}").unwrap();
    let mut prefs = Settings::load(dir.path()).unwrap();
    assert!(prefs.language == Language::System);
    for language in [Language::En, Language::Ru, Language::System] {
        prefs.language = language;
        prefs.save(dir.path()).unwrap();
        assert!(Settings::load(dir.path()).unwrap().language == language);
    }
}
