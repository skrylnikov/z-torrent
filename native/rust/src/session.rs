//! Managed, persistent swarms. The direct wire API remains independent of this runtime.
use crate::{BLOCK, INVALID, IO, bytes};
use anyhow::{Context, Result, bail, ensure};
use futures::StreamExt;
use librqbit_dht::Id20;
use tokio_util::sync::CancellationToken;
pub(crate) mod native;
#[cfg(feature = "rqbit")]
mod rqbit;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    net::SocketAddr,
    num::NonZeroU32,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    runtime::{Builder, Runtime},
    time::timeout,
};

const TIMEOUT: i32 = -5;
const CANCELLED: i32 = -6;

#[repr(C)]
#[derive(Default)]
struct Buffer {
    data: *mut u8,
    len: usize,
}

type Reply = std::result::Result<Vec<u8>, (i32, String)>;

unsafe fn reply(out: *mut Buffer, f: impl FnOnce() -> Reply) -> i32 {
    if out.is_null() {
        return INVALID;
    }
    let (code, data) = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(data)) => (0, data),
        Ok(Err((code, message))) => (code, message.into_bytes()),
        Err(_) => (IO, b"session operation panicked".to_vec()),
    };
    let mut buffer = Buffer::default();
    if !data.is_empty() {
        buffer.len = data.len();
        buffer.data = Box::into_raw(data.into_boxed_slice()).cast();
    }
    unsafe { out.write(buffer) };
    code
}

unsafe fn parse<T: serde::de::DeserializeOwned>(
    p: *const u8,
    n: usize,
) -> std::result::Result<T, (i32, String)> {
    if p.is_null() || n == 0 || n > 1024 * 1024 {
        return Err((INVALID, "expected 1..1048576 bytes of JSON".into()));
    }
    serde_json::from_slice(unsafe { std::slice::from_raw_parts(p, n) })
        .map_err(|e| (INVALID, e.to_string()))
}

type StoreRead =
    unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize, usize, *mut u8, usize) -> i32;
type StoreWrite =
    unsafe extern "C" fn(*mut std::ffi::c_void, *const u8, usize, *const u8, usize) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
struct Callbacks {
    context: *mut std::ffi::c_void,
    read: Option<StoreRead>,
    write: Option<StoreWrite>,
}
// The host contract requires thread-safe callbacks and a live context through close.
unsafe impl Send for Callbacks {}
unsafe impl Sync for Callbacks {}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_open(
    config: *const u8,
    n: usize,
    client: *mut *mut Client,
    out: *mut Buffer,
) -> i32 {
    unsafe { zt_session_open_with_store(config, n, std::ptr::null(), client, out) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_open_with_store(
    config: *const u8,
    n: usize,
    store: *const Callbacks,
    client: *mut *mut Client,
    out: *mut Buffer,
) -> i32 {
    if !client.is_null() {
        unsafe { client.write(std::ptr::null_mut()) };
    }
    unsafe {
        reply(out, || {
            if client.is_null() {
                return Err((INVALID, "missing session output".into()));
            }
            let mut cfg: Config = parse(config, n)?;
            if let Some(cb) = store.as_ref() {
                if cb.read.is_none() || cb.write.is_none() {
                    return Err((INVALID, "missing store callback".into()));
                }
                cfg.custom_store = Some(*cb);
            }
            let session = Client::open(cfg).map_err(|e| (IO, format!("{e:#}")))?;
            client.write(Box::into_raw(Box::new(session)));
            Ok(Vec::new())
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_call(
    client: *const Client,
    json: *const u8,
    n: usize,
    payload: *const u8,
    len: usize,
    timeout_ms: u32,
    out: *mut Buffer,
) -> i32 {
    unsafe {
        reply(out, || {
            let client = client.as_ref().ok_or((INVALID, "missing session".into()))?;
            if len > 64 * 1024 * 1024 || timeout_ms == 0 {
                return Err((
                    INVALID,
                    "expected a positive timeout and at most 64 MiB of metainfo".into(),
                ));
            }
            let data = if len == 0 {
                &[]
            } else {
                bytes(payload, len).map_err(|code| (code, "missing payload".into()))?
            };
            let cmd = parse(json, n)?;
            client.request(cmd, data, Duration::from_millis(timeout_ms.into()))
        })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_buffer_free(buffer: *mut Buffer) {
    if let Some(buf) = unsafe { buffer.as_mut() } {
        let Buffer { data, len } = std::mem::take(buf);
        if !data.is_null() {
            unsafe { drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, len))) };
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_subscribe(
    client: *const Client,
    wake: Option<unsafe extern "C" fn(usize)>,
    context: usize,
) -> i32 {
    let Some(client) = (unsafe { client.as_ref() }) else {
        return INVALID;
    };
    match &client.backend {
        Backend::Native(n) => {
            n.subscribe(
                wake.map(|f| Box::new(move || unsafe { f(context) }) as Box<dyn Fn() + Send>),
            );
            0
        }
        #[cfg(feature = "rqbit")]
        Backend::Rqbit(_) => INVALID,
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_cancel(client: *const Client) {
    if let Some(client) = unsafe { client.as_ref() } {
        client.cancel.cancel();
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn zt_session_close(client: *mut Client) {
    if !client.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let client = unsafe { Box::from_raw(client) };
            unsafe { zt_session_subscribe(&*client, None, 0) };
            client.stop();
        }));
    }
}

#[derive(Default, Deserialize, serde::Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Encryption {
    #[default]
    Off,
    Preferred,
    Required,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    engine: Option<Engine>,
    root: PathBuf,
    #[serde(skip)]
    download_roots: Vec<PathBuf>,
    state_dir: Option<PathBuf>,
    listen: Option<SocketAddr>,
    announce_port: Option<u16>,
    ipv4_only: Option<bool>,
    tcp: Option<bool>,
    ut_pex: Option<bool>,
    tcp_encryption: Option<Encryption>,
    utp: Option<bool>,
    webrtc: Option<bool>,
    web_seeds: Option<bool>,
    http_listen: Option<SocketAddr>,
    http_origin: Option<String>,
    ice_servers: Option<Vec<String>>,
    dht: Option<bool>,
    dht_port: Option<u16>,
    bootstrap: Option<Vec<String>>,
    trackers: Option<bool>,
    local_discovery: Option<bool>,
    upnp: Option<bool>,
    fast_resume: Option<bool>,
    read_ahead_bytes: Option<usize>,
    ram_bytes: Option<usize>,
    #[serde(skip)]
    custom_store: Option<Callbacks>,
    buffer_bytes: Option<usize>,
    cache_bytes: Option<usize>,
    nat_pmp: Option<bool>,
    nat_pmp_gateway: Option<std::net::SocketAddrV4>,
    peer_limit: Option<usize>,
    upload_slots: Option<usize>,
    download_slots: Option<usize>,
    workers: Option<usize>,
    download_bps: Option<NonZeroU32>,
    upload_bps: Option<NonZeroU32>,
}

#[derive(Deserialize, serde::Serialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Strategy {
    #[default]
    Sequential,
    Rarest,
}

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

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    SelectPieces {
        id: usize,
        start: usize,
        end: usize,
        priority: Option<u32>,
    },
    DeselectPieces {
        id: usize,
        start: usize,
        end: usize,
    },
    Critical {
        id: usize,
        start: usize,
        end: usize,
        enabled: Option<bool>,
    },
    Events {
        include_stats: Option<bool>,
        after: Option<u64>,
        limit: Option<usize>,
        wait: Option<bool>,
    },
    AddPeer {
        id: usize,
        addr: SocketAddr,
    },
    RemovePeer {
        id: usize,
        addr: SocketAddr,
    },
    Info,
    List,
    Inspect,
    Add {
        strategy: Option<Strategy>,
        url_list: Option<Vec<String>>,
        magnet: Option<String>,
        peers: Option<Vec<SocketAddr>>,
        only_files: Option<Vec<usize>>,
        overwrite: Option<bool>,
        paused: Option<bool>,
    },
    Resolve {
        magnet: String,
        peers: Option<Vec<SocketAddr>>,
    },
    Discover {
        hash: Id20Hex,
    },
    Seed {
        url_list: Option<Vec<String>>,
        version: Option<Version>,
        path: PathBuf,
        trackers: Option<Vec<String>>,
        piece_length: Option<u32>,
    },
    Status {
        id: usize,
    },
    Peers {
        id: usize,
    },
    Wait {
        id: usize,
    },
    Metainfo {
        id: usize,
    },
    Read {
        id: usize,
        file: usize,
        offset: u64,
        length: usize,
    },
    Pause {
        id: usize,
    },
    Resume {
        id: usize,
    },
    Remove {
        id: usize,
    },
    Select {
        id: usize,
        files: HashSet<usize>,
    },
    Limits {
        download_bps: Option<NonZeroU32>,
        upload_bps: Option<NonZeroU32>,
    },
}

#[derive(Deserialize)]
#[serde(try_from = "String")]
struct Id20Hex(Id20);

impl TryFrom<String> for Id20Hex {
    type Error = anyhow::Error;
    fn try_from(value: String) -> Result<Self> {
        ensure!(
            value.len() == 40 && value.bytes().all(|b| b.is_ascii_hexdigit()),
            "expected 40 hex digits"
        );
        Ok(Self(value.parse()?))
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Engine {
    Native,
    Rqbit,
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
                || (cfg.read_ahead_bytes.is_none()
                    && cfg.custom_store.is_none()
                    && cfg.ram_bytes.is_none()
                    && cfg.fast_resume.is_none()
                    && cfg.buffer_bytes.is_none()
                    && cfg.cache_bytes.is_none()),
            "memory and fast_resume options require native engine"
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
            Backend::Native(n) => self.runtime.block_on(n.stop()),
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
