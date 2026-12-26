//! Managed, persistent swarms. The direct wire API remains independent of this runtime.
mod command;
mod config;
mod ffi;
pub(crate) mod native;
#[cfg(feature = "rqbit")]
mod rqbit;

use crate::{BLOCK, IO};
use anyhow::{Context, Result, bail, ensure};
use command::Command;
use config::{Config, Encryption, Engine, Strategy};
use ffi::Callbacks;
use futures::StreamExt;
use librqbit_dht::Id20;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    net::SocketAddr,
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    runtime::{Builder, Runtime},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

const TIMEOUT: i32 = -5;
const CANCELLED: i32 = -6;

type Reply = std::result::Result<Vec<u8>, (i32, String)>;

/// Metadata format for newly created torrents.
#[derive(Debug, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Version {
    /// BitTorrent v1.
    V1,
    /// BitTorrent v2.
    V2,
    /// v1 and v2 metadata in the same file.
    Hybrid,
}

enum Backend {
    Native(Arc<native::Native>),
    #[cfg(feature = "rqbit")]
    Rqbit(rqbit::Rqbit),
}

struct Client {
    backend: Backend,
    cancel: CancellationToken,
    runtime: Runtime,
}

fn directory(path: &Path) -> Result<PathBuf> {
    ensure!(path.is_absolute(), "expected an absolute directory");
    std::fs::create_dir_all(path)?;
    Ok(path.canonicalize()?)
}

impl Client {
    fn request(&self, cmd: Command, data: &[u8], deadline: Duration) -> Reply {
        self.runtime.block_on(async {
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => {
                    Err((CANCELLED, "session cancelled".into()))
                }
                result = timeout(deadline, self.execute(cmd, data)) => {
                    result.map_err(|_| (TIMEOUT, "session operation timed out".into()))?
                        .map_err(|e| (IO, format!("{e:#}")))
                }
            }
        })
    }

    fn open(cfg: Config) -> Result<Self> {
        let workers = cfg.workers.unwrap_or(2);
        ensure!(
            (1..=32).contains(&workers),
            "workers must be between 1 and 32"
        );
        ensure!(
            cfg.upload_slots.is_none_or(|n| (1..=512).contains(&n)),
            "upload_slots must be 1..512"
        );
        ensure!(
            cfg.rebuffer_ms.unwrap_or(0) == 0
                || (cfg.playback_bps.is_some() && cfg.read_ahead_bytes != Some(0)),
            "rebuffer_ms requires playback_bps and read-ahead"
        );
        ensure!(cfg.peer_limit != Some(0), "invalid peer limit");
        ensure!(cfg.announce_port != Some(0), "invalid announce port");
        let root = directory(&cfg.root)?;
        let state = cfg.state_dir.as_deref().map(directory).transpose()?;
        if let Some(dir) = &state {
            ensure!(
                !dir.starts_with(&root) && !root.starts_with(dir),
                "keep session state separate from downloads"
            );
        }
        #[cfg(feature = "webrtc-rtc")]
        ensure!(
            (cfg.rtc_host.is_none() && !cfg.rtc_adaptive) || cfg.webrtc == Some(true),
            "rtc_host and rtc_adaptive require webrtc"
        );
        let compatibility = state
            .as_ref()
            .is_some_and(|p| p.join("session.json").exists());
        let runtime = Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;
        let use_rqbit = cfg
            .engine
            .as_ref()
            .map_or(compatibility, |e| *e == Engine::Rqbit);
        ensure!(
            !use_rqbit || (!cfg.webrtc.unwrap_or(false) && cfg.ice_servers.is_none()),
            "WebRTC requires the native engine"
        );
        ensure!(
            !use_rqbit
                || (!cfg.web_seeds.unwrap_or(false)
                    && cfg.http_listen.is_none()
                    && cfg.http_origin.is_none()),
            "Web Seeds and HTTP streaming require the native engine"
        );
        ensure!(
            !use_rqbit
                || (cfg.playback_bps.is_none()
                    && cfg.read_ahead_bytes.is_none()
                    && cfg.custom_store.is_none()
                    && cfg.ram_bytes.is_none()
                    && cfg.fast_resume.is_none()
                    && cfg.buffer_bytes.is_none()
                    && cfg.cache_bytes.is_none()),
            "memory and fast_resume options require native engine"
        );
        ensure!(
            !use_rqbit || cfg.session_peer_limit.is_none(),
            "session_peer_limit requires native engine"
        );
        ensure!(
            !use_rqbit || (cfg.upload_slots.is_none() && cfg.download_slots.is_none()),
            "upload_slots and download_slots require native engine"
        );
        ensure!(
            !use_rqbit || cfg.ut_pex.is_none(),
            "ut_pex requires native engine"
        );
        ensure!(
            !use_rqbit || (cfg.nat_pmp.is_none() && cfg.nat_pmp_gateway.is_none()),
            "NAT-PMP requires native engine"
        );
        ensure!(
            !use_rqbit || cfg.tcp_encryption.is_none(),
            "tcp_encryption requires native engine"
        );
        let (backend, cancel) = if !use_rqbit {
            ensure!(!compatibility, "legacy state requires the rqbit engine");
            let n = runtime.block_on(native::Native::open(cfg, root, state, false))?;
            let token = n.cancel.clone();
            (Backend::Native(n), token)
        } else {
            #[cfg(feature = "rqbit")]
            {
                let r = runtime.block_on(rqbit::Rqbit::open(cfg, workers, root, state))?;
                let token = r.token().clone();
                (Backend::Rqbit(r), token)
            }
            #[cfg(not(feature = "rqbit"))]
            bail!("rqbit compatibility engine disabled")
        };
        Ok(Self {
            backend,
            runtime,
            cancel,
        })
    }

    fn stop(&self) {
        #[cfg(feature = "rqbit")]
        if let Backend::Rqbit(r) = &self.backend {
            self.runtime.block_on(r.stop());
        }
        self.cancel.cancel();
        match &self.backend {
            Backend::Native(n) => {
                if let Err(e) = self.runtime.block_on(n.stop()) {
                    eprintln!("closing session: {e:#}");
                }
            }
            #[cfg(feature = "rqbit")]
            Backend::Rqbit(_) => (),
        }
    }

    async fn execute(&self, command: Command, data: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            data.is_empty()
                || matches!(
                    command,
                    Command::Add { magnet: None, .. } | Command::Inspect
                ),
            "unexpected binary input"
        );
        match &self.backend {
            Backend::Native(n) => n.execute(command, data).await,
            #[cfg(feature = "rqbit")]
            Backend::Rqbit(r) => r.execute(command, data).await,
        }
    }
}
