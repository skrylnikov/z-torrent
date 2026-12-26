use super::assets::local_asset;
use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
};
pub(super) struct PanelWorker {
    pub(super) digest: String,
    pub(super) child: Child,
}

impl PanelWorker {
    pub(super) async fn request(&mut self, input: &[u8]) -> Result<panel::Panel, Error> {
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

impl Manager {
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
