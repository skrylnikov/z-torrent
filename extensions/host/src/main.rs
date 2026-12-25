use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    env,
    fs::File,
    io::{Read, Write},
    net::SocketAddr,
    sync::Arc,
};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, oneshot};
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimitsBuilder};

const MAX: usize = 8 * 1024 * 1024;

struct Guest {
    engine: Engine,
    module: Module,
}

impl Guest {
    fn load(bytes: &[u8]) -> Result<Self> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module = Module::new(&engine, bytes)?;
        ensure!(module.imports().len() == 0, "unexpected imports");
        Ok(Self { engine, module })
    }

    fn call(&self, input: &[u8]) -> Result<Value> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(64 * 1024 * 1024)
            .memories(1)
            .tables(1)
            .table_elements(16384)
            .build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|s| s);
        store.set_fuel(100_000_000)?;
        let instance = Linker::new(&self.engine).instantiate_and_start(&mut store, &self.module)?;
        let memory = instance
            .get_memory(&store, "memory")
            .context("missing memory")?;
        let alloc = instance.get_typed_func::<u32, u32>(&store, "zt_alloc")?;
        let run = instance.get_typed_func::<(u32, u32), u64>(&store, "zt_request_v1")?;
        let n = u32::try_from(input.len())?;
        let ptr = alloc.call(&mut store, n)?;
        memory.write(&mut store, ptr as usize, input)?;
        let result = run.call(&mut store, (ptr, n))?;
        let len = result as u32 as usize;
        ensure!(len <= MAX, "response too large");
        let mut out = vec![0; len];
        memory.read(&store, (result >> 32) as usize, &mut out)?;
        Ok(serde_json::from_slice(&out)?)
    }
}

type Request = (Value, oneshot::Sender<Result<Value>>);
struct App {
    auth: String,
    session: Option<String>,
    requests: mpsc::Sender<Request>,
}

async fn handle(
    State(app): State<Arc<App>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers
        .get("authorization")
        .map(|v| v.as_bytes())
        .unwrap_or_default();
    if !bool::from(auth.ct_eq(app.auth.as_bytes())) {
        return (
            StatusCode::UNAUTHORIZED,
            [("www-authenticate", "Basic realm=\"Z-Torrent\"")],
        )
            .into_response();
    }
    let key = "x-transmission-session-id";
    if let Some(session) = &app.session
        && headers.get(key).map(|v| v.as_bytes()) != Some(session.as_bytes())
    {
        return (StatusCode::CONFLICT, [(key, session.clone())]).into_response();
    }
    let Ok(request) = serde_json::from_slice(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (tx, rx) = oneshot::channel();
    if app.requests.try_send((request, tx)).is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match rx.await {
        Ok(Ok(reply)) => Json(reply).into_response(),
        _ => StatusCode::BAD_GATEWAY.into_response(),
    }
}

// Keep reading even when HTTP is idle so a parent crash closes the listener.
fn read_frames(tx: std::sync::mpsc::SyncSender<Vec<u8>>) -> Result<()> {
    let mut input = std::io::stdin().lock();
    loop {
        let mut size = [0; 4];
        input.read_exact(&mut size)?;
        let n = u32::from_be_bytes(size) as usize;
        ensure!(n <= MAX, "invalid frame length");
        let mut frame = vec![0; n];
        input.read_exact(&mut frame)?;
        tx.send(frame)?;
    }
}

fn worker(
    guest: Guest,
    can_write: bool,
    can_delete: bool,
    mut queue: mpsc::Receiver<Request>,
    frames: std::sync::mpsc::Receiver<Vec<u8>>,
) -> Result<()> {
    let mut output = std::io::stdout().lock();
    while let Some((request, reply)) = queue.blocking_recv() {
        output.write_all(&[1])?;
        output.flush()?;
        let frame = frames.recv()?;
        let mut input: Value = serde_json::from_slice(&frame)?;
        let writable = can_write && input["writable"] == true;
        input["writable"] = json!(writable);
        input["request"] = request;
        let mut result = guest.call(&serde_json::to_vec(&input)?);
        if let Ok(value) = &result
            && let Some(command) = value.get("$command")
        {
            let bytes = serde_json::to_vec(command)?;
            let response = if !writable {
                json!({"error":"extension writes disabled"})
            } else if command["delete"] == true && !can_delete {
                json!({"error":"missing files.delete permission"})
            } else if bytes.len() > MAX {
                json!({"error":"command too large"})
            } else {
                output.write_all(&[2])?;
                output.write_all(&(bytes.len() as u32).to_be_bytes())?;
                output.write_all(&bytes)?;
                output.flush()?;
                serde_json::from_slice(&frames.recv()?)?
            };
            input["response"] = response;
            result = guest.call(&serde_json::to_vec(&input)?);
        }
        if let Err(e) = &result {
            eprintln!("Extension failed: {e}")
        }
        let _ = reply.send(result);
    }
    Ok(())
}

// Read-only UI guests never enter the HTTP server or the command protocol.
fn panels(guest: Guest) -> Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    loop {
        let mut size = [0; 4];
        if input.read(&mut size[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut size[1..])?;
        let len = u32::from_be_bytes(size) as usize;
        ensure!(len <= MAX, "invalid panel input");
        let mut frame = vec![0; len];
        input.read_exact(&mut frame)?;
        let result = serde_json::to_vec(&guest.call(&frame)?)?;
        ensure!(result.len() <= 32768, "panel too large");
        output.write_all(&(result.len() as u32).to_be_bytes())?;
        output.write_all(&result)?;
        output.flush()?;
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let addr: SocketAddr = env::var("ZT_EXTENSION_BIND")
        .unwrap_or_else(|_| "127.0.0.1:9091".into())
        .parse()?;
    ensure!(addr.ip().is_loopback(), "only loopback is supported");
    let inspect = env::args().nth(1).as_deref() == Some("--inspect");
    let panel = env::args().nth(1).as_deref() == Some("--panel");
    let password = env::var("ZT_EXTENSION_PASSWORD").unwrap_or_default();
    ensure!(
        inspect || panel || password.len() >= 12,
        "extension password requires 12+ bytes"
    );
    let mut archive = zip::ZipArchive::new(File::open(env::var("ZT_EXTENSION_PACKAGE")?)?)?;
    let manifest: Value = serde_json::from_reader(archive.by_name("manifest.json")?.take(4096))?;
    let can_delete =
        manifest["permissions"] == json!(["torrents.read", "torrents.write", "files.delete"]);
    let can_write =
        can_delete || manifest["permissions"] == json!(["torrents.read", "torrents.write"]);
    ensure!(
        manifest["abi"] == 1
            && (can_write || manifest["permissions"] == json!(["torrents.read"]))
            && matches!(
                manifest["transport"].as_str(),
                Some("json" | "transmission")
            ),
        "unsupported manifest"
    );
    let route = manifest["route"].as_str().context("missing route")?;
    ensure!(
        route.starts_with('/')
            && route.len() <= 128
            && route
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b)),
        "invalid route"
    );
    let mut bytes = Vec::new();
    archive
        .by_name("extension.wasm")?
        .take((MAX + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX, "module too large");
    let guest = Guest::load(&bytes)?;
    if panel {
        ensure!(
            manifest["panel"] == true && manifest["transport"] == "json" && !can_write,
            "expected read-only panel"
        );
        return panels(guest);
    }
    if inspect {
        let limits = StoreLimitsBuilder::new()
            .memory_size(64 * 1024 * 1024)
            .memories(1)
            .tables(1)
            .table_elements(16384)
            .build();
        let mut store = Store::new(&guest.engine, limits);
        store.limiter(|s| s);
        store.set_fuel(100_000_000)?;
        let instance =
            Linker::new(&guest.engine).instantiate_and_start(&mut store, &guest.module)?;
        instance
            .get_memory(&store, "memory")
            .context("missing memory")?;
        instance.get_typed_func::<u32, u32>(&store, "zt_alloc")?;
        instance.get_typed_func::<(u32, u32), u64>(&store, "zt_request_v1")?;
        println!("{manifest}");
        return Ok(());
    }
    let (tx, rx) = mpsc::channel(8);
    let app = Arc::new(App {
        auth: format!("Basic {}", STANDARD.encode(format!("ztorrent:{password}"))),
        session: (manifest["transport"] == "transmission")
            .then(|| format!("{:032x}", rand::random::<u128>())),
        requests: tx,
    });
    let router = Router::new()
        .route(route, get(handle).post(handle))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("Extension listening on {}", listener.local_addr()?);
    if env::var_os("ZT_MANAGED").is_some() {
        std::io::stdout().write_all(&[127])?;
        std::io::stdout().flush()?;
    }
    let (writer, reader) = std::sync::mpsc::sync_channel(1);
    let (closed, eof) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = closed.send(read_frames(writer));
    });
    let task =
        tokio::task::spawn_blocking(move || worker(guest, can_write, can_delete, rx, reader));
    tokio::select! {
       result=eof=>result??,
       result=task=>result??,
       result=axum::serve(listener,router)=>result?,
    }
    Ok(())
}
