use super::assets::local_asset;
use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
};
pub(super) struct PanelWorker {
    pub(super) digest: String,
    child: Child,
}

impl PanelWorker {
    fn spawn(mut command: Command, digest: String, path: &Path) -> Result<Self, Error> {
        verify(path, &digest)?;
        let child = command
            .arg("--panel")
            .env("ZT_EXTENSION_PACKAGE", path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(Self { digest, child })
    }

    async fn legacy_host(&mut self, error: &Error) -> bool {
        use std::io::ErrorKind;
        if !error.downcast_ref::<std::io::Error>().is_some_and(|e| {
            matches!(
                e.kind(),
                ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset
            )
        }) {
            return false;
        }
        let Some(stderr) = self.child.stderr.take() else {
            return false;
        };
        let mut message = Vec::new();
        matches!(
            timeout(
                Duration::from_secs(1),
                stderr.take(256).read_to_end(&mut message)
            )
            .await,
            Ok(Ok(_))
        ) && message.trim_ascii() == b"Error: extension password requires 12+ bytes"
    }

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
        let panel: panel::Panel = serde_json::from_slice(&reply)?;
        if !panel.valid() {
            return Err(Error::msg("Invalid panel"));
        }
        Ok(panel)
    }
}

impl Manager {
    pub(super) fn panel_host(&self) -> PathBuf {
        self.dir.join(format!("panel-{HOST}"))
    }

    pub(super) async fn request_panel(
        &mut self,
        digest: String,
        path: PathBuf,
        input: &[u8],
    ) -> Result<panel::Panel, Error> {
        // Only a successful exchange may return the pipe to the worker cache.
        let mut worker = match self.worker.take() {
            Some(worker) if worker.digest == digest => worker,
            _ => PanelWorker::spawn(self.runtime_for(true)?, digest.clone(), &path)?,
        };
        let deadline = Duration::from_secs(3);
        let panel = match timeout(deadline, worker.request(input)).await? {
            Ok(panel) => panel,
            Err(error)
                if self.installed.panel_runtime.is_none() && worker.legacy_host(&error).await =>
            {
                // Older RPC hosts require a password before parsing --panel. Keep any
                // live RPC process and its executable intact, including on Windows.
                drop(worker);
                let bytes = asset(HOST)
                    .await
                    .map_err(|e| Error::msg(format!("Panel runtime upgrade failed: {e}")))?;
                let hash = super::digest(&bytes);
                let host = self.panel_host();
                write(&host, &bytes, true)?;
                verify(&host, &hash)?;
                worker = PanelWorker::spawn(runtime_command(host), digest, &path)?;
                let panel = timeout(deadline, worker.request(input)).await??;
                let mut next = self.installed.clone();
                next.panel_runtime = Some(hash);
                self.commit(next)?;
                panel
            }
            Err(error) => return Err(error),
        };
        self.worker = Some(worker);
        Ok(panel)
    }

    pub(super) fn runtime(&self) -> Result<Command, Error> {
        self.runtime_for(false)
    }

    pub(super) fn runtime_for(&self, panel: bool) -> Result<Command, Error> {
        let path = self.dir.join(HOST);
        verify(
            &path,
            self.installed
                .runtime
                .as_deref()
                .ok_or_else(|| Error::msg("Install runtime first"))?,
        )?;
        // Bundled builds can run IPC panels even if an older HTTP-only host was installed.
        let path = if !panel {
            path
        } else if let Some(hash) = &self.installed.panel_runtime {
            let upgraded = self.panel_host();
            verify(&upgraded, hash)?;
            upgraded
        } else {
            local_asset(HOST)?.unwrap_or(path)
        };
        Ok(runtime_command(path))
    }

    pub(super) fn package_path(&self, p: &Package) -> Result<PathBuf, Error> {
        if p.digest.len() != 64 || !p.digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::msg("Invalid package digest"));
        }
        Ok(self.dir.join(format!("{}.zext", p.digest)))
    }

    pub(super) async fn launch(
        &self,
        client: &Arc<Client>,
        p: &Package,
    ) -> Result<Option<Host>, Error> {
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
        Ok(Some(bridge::start(
            client,
            child,
            p.writable,
            p.delete,
            crate::download_slots(),
        )))
    }
}

fn runtime_command(path: PathBuf) -> Command {
    let mut command = Command::new(path);
    command.env_clear().kill_on_drop(true);
    if let Some(root) = env::var_os("SYSTEMROOT") {
        command.env("SYSTEMROOT", root);
    }
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    command
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn failed_host(message: &str, hash: String) -> Result<PanelWorker, Error> {
        let child = runtime_command("/bin/sh".into())
            .args(["-c", r#"echo "$1" >&2; exit 1"#, "host", message])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(PanelWorker {
            digest: hash,
            child,
        })
    }

    const LEGACY: &str = "Error: extension password requires 12+ bytes";

    #[tokio::test]
    async fn only_rpc_password_failure_triggers_upgrade() -> Result<(), Error> {
        for (message, legacy) in [
            (LEGACY, true),
            ("Error: invalid package", false),
            ("", false),
        ] {
            let mut worker = failed_host(message, String::new())?;
            let Err(error) = worker.request(b"{}").await else {
                panic!("expected host failure")
            };
            assert_eq!(worker.legacy_host(&error).await, legacy);
        }
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires extensions/build.sh"]
    async fn upgrades_legacy_panel_and_preserves_rpc_host() -> Result<(), Error> {
        let mut random = [0; 12];
        getrandom::fill(&mut random)?;
        let root = env::temp_dir().join(format!("zt-panel-{}", digest(&random)));
        fs::create_dir(&root)?;
        let mut manager = Manager::new(&root);
        fs::create_dir(&manager.dir)?;
        let host = manager.dir.join(HOST);
        let rpc = b"old rpc host";
        write(&host, rpc, true)?;
        manager.commit(Installed {
            runtime: Some(digest(rpc)),
            ..Default::default()
        })?;
        let path = local_asset("media-player.zext")?.expect("build media extension");
        assert!(local_asset(HOST)?.is_some());
        let hash = digest(&fs::read(&path)?);
        manager.worker = Some(failed_host(LEGACY, hash.clone())?);
        let input = br#"{"torrents":[],"request":{"method":"ui.panel","language":"ru","section":"movies","page":0,"media":[{"name":"test.mkv","size":7516192768,"mime":"video/x-matroska"}]}}"#;
        let panel = manager
            .request_panel(hash.clone(), path.clone(), input)
            .await?;
        assert!(!panel.rows.is_empty());
        manager.shutdown().await;
        let mut restarted = Manager::new(&root);
        assert!(restarted.installed.panel_runtime.is_some());
        restarted.request_panel(hash, path, input).await?;
        restarted.shutdown().await;
        assert_eq!(fs::read(host)?, rpc);
        write(&restarted.panel_host(), b"modified", true)?;
        assert!(restarted.runtime_for(true).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
