mod ip;
mod registry;
mod ws;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::HeaderMap,
    routing::{get, post},
};
use registry::{Id, MAX_QUERY, Registry};
use serde_json::{Value, json};
use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::{Arc, atomic::Ordering::Relaxed},
};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct App {
    reg: Arc<Registry>,
    proxy: Option<IpAddr>,
    connections: Arc<Semaphore>,
}
impl App {
    fn ip(&self, addr: SocketAddr, headers: &HeaderMap) -> IpAddr {
        let ip = addr.ip().to_canonical();
        if self.proxy == Some(ip)
            && let Some(real) = headers
                .get("x-forwarded-for")
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.rsplit(',').next()?.trim().parse::<IpAddr>().ok())
        {
            return real.to_canonical();
        }
        ip
    }
}

async fn availability(
    State(app): State<App>,
    Json(hashes): Json<Vec<String>>,
) -> Result<Json<Value>, axum::http::StatusCode> {
    let bad = axum::http::StatusCode::BAD_REQUEST;
    if hashes.is_empty() || hashes.len() > MAX_QUERY {
        return Err(bad);
    }
    let mut result = json!({});
    for hash in hashes {
        if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad);
        }
        let mut id: Id = [0; 20];
        hex::decode_to_slice(&hash[..40], &mut id).map_err(|_| bad)?;
        let stats = app.reg.stats(id);
        result[hash] = json!({"seeds":stats.complete,"webrtc":stats.webrtc});
    }
    Ok(Json(result))
}

async fn metrics(State(app): State<App>) -> String {
    let (s, m) = app.reg.counts();
    format!(
        "zt_tracker_swarms {s}\nzt_tracker_memberships {m}\nzt_tracker_announces_total {}\nzt_tracker_demand_total {}\nzt_tracker_dropped_total {}\nzt_tracker_websockets {}\n",
        app.reg.announces.load(Relaxed),
        app.reg.demands.load(Relaxed),
        app.reg.dropped.load(Relaxed),
        100_000 - app.connections.available_permits()
    )
}
async fn stats(
    State(app): State<App>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> axum::response::Response {
    use axum::response::{Html, IntoResponse};
    static SNAPSHOT: Semaphore = Semaphore::const_new(1);
    let Ok(slot) = SNAPSHOT.try_acquire() else {
        return axum::http::StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    let Ok(data) = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        app.reg.summary()
    })
    .await
    else {
        return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if uri.path() == "/stats.json"
        || headers
            .get("accept")
            .is_some_and(|v| v == "application/json")
    {
        return Json(data).into_response();
    }
    Html(format!("<title>Z-Torrent Tracker</title><h1>{} torrents ({} active)</h1><h2>{} peers</h2><pre>{data:#}</pre>", data["torrents"], data["activeTorrents"], data["peersAll"])).into_response()
}
async fn announce(State(app): State<App>, req: axum::extract::Request) -> axum::response::Response {
    use axum::{handler::Handler, response::IntoResponse};
    if req.headers().contains_key("upgrade") {
        ws::upgrade.call(req, app).await.into_response()
    } else {
        ip::http.call(req, app).await.into_response()
    }
}

#[tokio::main]
async fn main() -> io::Result<()> {
    let port = std::env::var("PORT")
        .unwrap_or("8000".into())
        .parse()
        .expect("invalid PORT");
    let bind = std::env::var("ZT_BIND")
        .unwrap_or("::".into())
        .parse()
        .expect("invalid ZT_BIND");
    let addr = SocketAddr::new(bind, port);
    let tcp = socket2::Socket::new(
        socket2::Domain::for_address(addr),
        socket2::Type::STREAM,
        None,
    )?;
    let udp = socket2::Socket::new(
        socket2::Domain::for_address(addr),
        socket2::Type::DGRAM,
        None,
    )?;
    for s in [&tcp, &udp] {
        if bind.is_unspecified() && bind.is_ipv6() {
            s.set_only_v6(false)?;
        }
        s.set_nonblocking(true)?;
    }
    tcp.set_reuse_address(true)?;
    tcp.bind(&addr.into())?;
    tcp.listen(1024)?;
    let listener = tokio::net::TcpListener::from_std(tcp.into())?;
    udp.bind(&listener.local_addr()?.into())?;
    let socket = tokio::net::UdpSocket::from_std(udp.into())?;
    let app = App {
        reg: Arc::new(Registry::default()),
        proxy: std::env::var("ZT_TRUSTED_PROXY")
            .ok()
            .map(|s| s.parse().expect("invalid proxy address")),
        connections: Arc::new(Semaphore::new(100_000)),
    };
    let reg = app.reg.clone();
    let router = Router::new()
        .route("/", get(ws::upgrade))
        .route("/announce", get(announce))
        .route("/scrape", get(ip::http))
        .route("/v1/session", get(ws::upgrade))
        .route("/v1/availability", post(availability))
        .route("/stats", get(stats))
        .route("/stats.json", get(stats))
        .route("/health", get(|| async { "ok" }))
        .route("/metrics", get(metrics))
        .layer(DefaultBodyLimit::max(32768))
        .with_state(app);
    eprintln!("Z-Torrent Tracker listening on {}", listener.local_addr()?);
    tokio::select! {
        result=axum::serve(listener,router.into_make_service_with_connect_info::<SocketAddr>())=>result,
        result=ip::udp(socket,reg.clone())=>result,
        _=reg.expire()=>Ok(()),
        _=tokio::signal::ctrl_c()=>Ok(()),
    }
}
