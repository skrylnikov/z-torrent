//! Managed, persistent swarms.
mod command;
mod config;
mod ffi;
pub(crate) mod native;

use crate::{BLOCK, IO};
use anyhow::{Context, Result, bail, ensure};
use command::Command;
use config::{Config, Encryption, Strategy};
use ffi::Callbacks;
use futures::StreamExt;
use librqbit_core::hash_id::Id20;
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

struct Client {
    native: Arc<native::Native>,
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
                _ = self.native.cancel.cancelled() => {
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
        #[cfg(feature = "webrtc")]
        ensure!(
            (cfg.rtc_host.is_none() && !cfg.rtc_adaptive) || cfg.webrtc == Some(true),
            "rtc_host and rtc_adaptive require webrtc"
        );
        let runtime = Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
            .build()?;
        let native = runtime.block_on(native::Native::open(cfg, root, state, false))?;
        Ok(Self { native, runtime })
    }

    fn stop(&self) {
        self.native.cancel.cancel();
        if let Err(e) = self.runtime.block_on(self.native.stop()) {
            eprintln!("closing session: {e:#}");
        }
    }

    async fn execute(&self, command: Command, data: &[u8]) -> Result<Vec<u8>> {
        ensure!(
            data.is_empty()
                || matches!(
                    command,
                    Command::Add { magnet: None, .. } | Command::Inspect | Command::DhtPut { .. }
                ),
            "unexpected binary input"
        );
        self.native.execute(command, data).await
    }
}
