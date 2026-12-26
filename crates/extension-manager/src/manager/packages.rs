use super::*;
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

impl Manager {
    pub(super) async fn install_runtime(&mut self) -> Result<(), Error> {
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

    pub(super) async fn install_package(&mut self, bytes: Vec<u8>) -> Result<(), Error> {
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
}
