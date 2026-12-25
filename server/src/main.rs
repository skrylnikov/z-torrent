#[path = "../../extensions/bridge.rs"]
mod extensions;
macro_rules! tr {
    ($ru:literal, $en:literal) => {
        if crate::russian() { $ru } else { $en }
    };
}

macro_rules! tf {
    ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if crate::russian() { format!($ru $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

tokio::task_local! { static RUSSIAN: bool; }

fn russian() -> bool {
    RUSSIAN.try_with(|ru| *ru).unwrap_or(false)
}

use std::{env, fs, path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::{signal, time::timeout};
use tower_http::services::ServeDir;
use ztorrent_rust::Client;

#[path = "../../desktop/src/diagnostics.rs"]
mod diagnostics;
mod inspect;
#[path = "../../desktop/src/ports.rs"]
mod ports;
mod settings;
use settings::{Config, Settings};

type Session = State<Arc<Client>>;
type Failure = (StatusCode, String);

async fn list(
    State(client): Session,
    axum::Extension(config): axum::Extension<Arc<Config>>,
) -> Json<Value> {
    let rows: Vec<_> = client
        .torrents()
        .into_iter()
        .filter_map(|torrent| {
            let s = torrent.status().ok()?;
            Some(json!({
                "known": torrent.peer_candidates().unwrap_or_default(),
                "id": torrent.info_hash().ok()?,
                "name": s.name, "size": s.total_bytes,
                "done": s.progress_bytes, "down": s.download_bps, "up": s.upload_bps,
                "peers": s.peers, "seeds": s.seeds, "uploaded": s.uploaded_bytes,"lifetime":s.lifetime,
                "paused": s.paused, "queued":s.queued, "finished": s.finished, "error": s.error
            }))
        })
        .collect();
    let sidebar = config
        .extensions
        .try_lock()
        .ok()
        .map(|manager| manager.sidebar());
    Json(
        json!({"sidebar":sidebar,"statistics":client.statistics(),"rows":rows,"nodes":client.dht_nodes(),"port":client.local_addr().port()}),
    )
}

async fn add(
    State(client): Session,
    Path(kind): Path<String>,
    body: Bytes,
) -> Result<StatusCode, Failure> {
    let result = match kind.as_str() {
        "file" => client.add(body.as_ref()).await,
        "magnet" => {
            let uri = std::str::from_utf8(&body).unwrap_or_default().trim();
            if !uri.starts_with("magnet:?") {
                return Err((
                    StatusCode::BAD_REQUEST,
                    tr!("Нужна magnet-ссылка", "Magnet link required").into(),
                ));
            }
            timeout(Duration::from_secs(120), client.add(uri))
                .await
                .map_err(|_| {
                    (
                        StatusCode::GATEWAY_TIMEOUT,
                        tr!(
                            "Не удалось получить метаданные за 2 минуты",
                            "Metadata request timed out after 2 minutes"
                        )
                        .into(),
                    )
                })?
        }
        _ => return Err((StatusCode::NOT_FOUND, kind)),
    };
    result.map_err(|e| (StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    Ok(StatusCode::CREATED)
}

async fn change(
    State(client): Session,
    Path((id, action)): Path<(String, String)>,
) -> Result<StatusCode, Failure> {
    let torrent = inspect::find(&client, &id)?;
    match action.as_str() {
        "pause" => torrent.pause().await,
        "resume" => torrent.resume().await,
        "remove" => torrent.remove().await,
        _ => return Err((StatusCode::NOT_FOUND, action)),
    }
    .map_err(|e| (StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn extension_list(
    axum::Extension(config): axum::Extension<Arc<Config>>,
) -> Json<extensions::manager::View> {
    Json(config.extensions.lock().await.view())
}

async fn extension_action(
    State(client): Session,
    axum::Extension(config): axum::Extension<Arc<Config>>,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    let action = serde_json::from_slice(&body).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "Invalid extension action".to_string(),
        )
    })?;
    manage(&client, &config, action).await
}

async fn extension_upload(
    State(client): Session,
    axum::Extension(config): axum::Extension<Arc<Config>>,
    body: Bytes,
) -> Result<Json<Value>, Failure> {
    manage(
        &client,
        &config,
        extensions::manager::Action::Import(body.to_vec()),
    )
    .await
}

async fn manage(
    client: &Arc<Client>,
    config: &Config,
    action: extensions::manager::Action,
) -> Result<Json<Value>, Failure> {
    let mut manager = config.extensions.lock().await;
    let reply = manager
        .apply(client, action)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let state = manager.view();
    drop(manager);
    Ok(Json(
        json!({"state":state,"password":reply.password,"panel":reply.panel,"tracks":reply.tracks,"page":reply.page,"more":reply.more}),
    ))
}

fn app(client: Arc<Client>, password: String, config: Arc<Config>) -> Router {
    let token = format!("Bearer {password}");
    Router::new()
        .route("/api/torrents", get(list))
        .route("/api/torrents/{kind}", post(add).get(inspect::inspect))
        .route(
            "/api/settings",
            get(settings::get_settings).post(settings::save),
        )
        .route("/api/torrents/{id}/files/{index}", get(inspect::download))
        .route(
            "/api/extensions",
            get(extension_list).post(extension_action),
        )
        .route(
            "/api/extensions/package",
            post(extension_upload).layer(DefaultBodyLimit::max(10 << 20)),
        )
        .route("/api/probe", post(settings::probe))
        .route("/api/torrents/{id}/{action}", post(change))
        .route_layer(middleware::from_fn(|req: Request, next: Next| {
            let ru = req
                .headers()
                .get("accept-language")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|lang| {
                    lang.split(['-', ',', ';'])
                        .next()
                        .is_some_and(|code| code.eq_ignore_ascii_case("ru"))
                });
            RUSSIAN.scope(ru, next.run(req))
        }))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .route_layer(middleware::from_fn(move |req: Request, next: Next| {
            let authorized = req
                .headers()
                .get("authorization")
                .is_some_and(|v| bool::from(v.as_bytes().ct_eq(token.as_bytes())));
            async move {
                if !authorized {
                    return Err(StatusCode::UNAUTHORIZED);
                }
                let mut response: Response = next.run(req).await;
                response
                    .headers_mut()
                    .insert("cache-control", "no-store".parse().unwrap());
                Ok(response)
            }
        }))
        .route("/media/{token}", get(playback))
        .route("/media/{token}/cover", get(artwork))
        .layer(axum::Extension(config))
        .fallback_service(ServeDir::new("web/dist"))
        .with_state(client)
}

async fn artwork(
    axum::Extension(config): axum::Extension<Arc<Config>>,
    Path(token): Path<String>,
) -> Result<Response, StatusCode> {
    let source = config
        .extensions
        .lock()
        .await
        .player
        .artwork(&token)
        .ok_or(StatusCode::NOT_FOUND)?;
    let bytes = source.load().await.ok_or(StatusCode::NOT_FOUND)?;
    Ok(Response::builder()
        .header("content-type", "image/jpeg")
        .header("cache-control", "private, no-store")
        .header("cross-origin-resource-policy", "same-origin")
        .body(axum::body::Body::from(bytes))
        .unwrap())
}

async fn playback(
    axum::Extension(config): axum::Extension<Arc<Config>>,
    Path(token): Path<String>,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
) -> Result<Response, StatusCode> {
    config
        .extensions
        .lock()
        .await
        .player
        .serve(&token, method, headers)
}

async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term = signal::unix::signal(signal::unix::SignalKind::terminate()).unwrap();
        tokio::select! { _ = term.recv()=>{}, _ = signal::ctrl_c()=>{} }
    }
    #[cfg(not(unix))]
    let _ = signal::ctrl_c().await;
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let password = env::var("ZT_PASSWORD")?;
    anyhow::ensure!(
        password.len() >= 12 && password.bytes().all(|b| b.is_ascii_graphic()),
        "ZT_PASSWORD requires 12+ printable ASCII characters without spaces"
    );
    let root = PathBuf::from(env::var("ZT_DATA").unwrap_or_else(|_| "data".into()));
    fs::create_dir_all(root.join("downloads"))?;
    let lock = fs::File::create(root.join("session.lock"))?;
    lock.try_lock()?;
    let listener = tokio::net::TcpListener::bind(
        env::var("ZT_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into()),
    )
    .await?;
    let root = root.canonicalize()?;
    let p = Settings::load(&root)?;
    let contacts = env::var("ZT_DHT_CONTACTS")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .take(32)
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()?;
    let client = Arc::new(
        Client::builder()
            .download_slots(extensions::download_slots())
            .listen(([0, 0, 0, 0], p.port).into())
            .utp(p.utp)
            .dht(p.dht)
            .dht_contacts(contacts)
            .trackers(p.trackers)
            .peer_exchange(p.pex)
            .web_seeds(p.web_seeds)
            .download_dir(root.join("downloads"))
            .state_dir(root.join("resume"))
            .build_sqlite()
            .await?,
    );
    p.apply(&root, &client)?;
    let config = Arc::new(Config::new(&client, root, p));
    config.extensions.lock().await.restore(&client).await;
    let background = tokio::spawn(extensions::manager::Manager::background(
        config.extensions.clone(),
        client.clone(),
    ));
    println!("Z-Torrent listening on {}", listener.local_addr()?);
    let result = axum::serve(listener, app(client.clone(), password, config.clone()))
        .with_graceful_shutdown(shutdown())
        .await;
    background.abort();
    let _ = background.await;
    config.extensions.lock().await.shutdown().await;
    if let Some(c) = Arc::into_inner(config) {
        c.forwarding.shutdown().await;
    }
    if let Some(client) = Arc::into_inner(client) {
        client.close().await;
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use tower::ServiceExt;

    async fn call(app: &Router, path: &str, data: &[u8]) -> Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/torrents{path}"))
                    .method(if path.is_empty() { "GET" } else { "POST" })
                    .header("authorization", "Bearer test")
                    .body(Body::from(data.to_vec()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn rows(app: &Router) -> Value {
        let response = call(app, "", &[]).await;
        assert_eq!(response.status(), 200);
        let body = to_bytes(response.into_body(), 65536).await.unwrap();
        serde_json::from_slice::<Value>(&body).unwrap()["rows"].take()
    }

    #[tokio::test]
    async fn queue_survives_restart_and_removal_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let downloads = dir.path().join("downloads");
        let build = || {
            Client::builder()
                .listen(([127, 0, 0, 1], 0).into())
                .dht(false)
                .trackers(false)
                .download_dir(downloads.clone())
                .state_dir(dir.path().join("state"))
                .build_sqlite()
        };
        let client = Arc::new(build().await.unwrap());
        let router = app(
            client.clone(),
            "test".into(),
            Arc::new(Config::new(
                &client,
                dir.path().to_owned(),
                Settings::default(),
            )),
        );
        let req = Request::get("/api/torrents").body(Body::empty()).unwrap();
        assert_eq!(router.clone().oneshot(req).await.unwrap().status(), 401);
        for (locale, expected) in [
            ("ru-RU", "Нужна magnet-ссылка"),
            ("en", "Magnet link required"),
        ] {
            let req = Request::post("/api/torrents/magnet")
                .header("authorization", "Bearer test")
                .header("accept-language", locale)
                .body(Body::from("https://example.org"))
                .unwrap();
            let response = router.clone().oneshot(req).await.unwrap();
            assert_eq!(response.status(), 400);
            assert_eq!(
                axum::body::to_bytes(response.into_body(), 1024)
                    .await
                    .unwrap(),
                expected
            );
        }
        let file = include_bytes!("../../packages/fixtures/fixtures/numbers.torrent");
        assert_eq!(call(&router, "/file", file).await.status(), 201);
        let id = rows(&router).await[0]["id"].as_str().unwrap().to_owned();
        assert_eq!(
            call(&router, &format!("/{id}/pause"), &[]).await.status(),
            204
        );
        fs::create_dir_all(downloads.join("numbers")).unwrap();
        for entry in fs::read_dir("../packages/fixtures/fixtures/numbers").unwrap() {
            let entry = entry.unwrap();
            fs::copy(
                entry.path(),
                downloads.join("numbers").join(entry.file_name()),
            )
            .unwrap();
        }
        drop(router);
        Arc::into_inner(client).unwrap().close().await;
        let client = Arc::new(build().await.unwrap());
        let router = app(
            client.clone(),
            "test".into(),
            Arc::new(Config::new(
                &client,
                dir.path().to_owned(),
                Settings::default(),
            )),
        );
        assert_eq!(rows(&router).await[0]["paused"], true);
        for action in ["resume", "remove"] {
            assert_eq!(
                call(&router, &format!("/{id}/{action}"), &[])
                    .await
                    .status(),
                204
            );
        }
        assert_eq!(rows(&router).await, json!([]));
        assert_eq!(
            fs::read(downloads.join("numbers/1.txt")).unwrap(),
            include_bytes!("../../packages/fixtures/fixtures/numbers/1.txt")
        );
        drop(router);
        Arc::into_inner(client).unwrap().close().await;
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_discovers_seed_via_tracker() -> anyhow::Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let root = tempfile::tempdir()?;
        let local = |name: &str| {
            Client::builder()
                .download_dir(root.path().join(name))
                .listen(([127, 0, 0, 1], 0).into())
                .dht(false)
        };
        let source = local("source").trackers(false).build().await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/announce", listener.local_addr()?);
        let port = source.local_addr().port();
        let data = vec![7u8; 65536];
        fs::write(root.path().join("source/data"), &data)?;
        let seed = source
            .seed_with("data", ztorrent_rust::Version::V1, vec![url])
            .await?;
        let file = root.path().join("data.torrent");
        fs::write(&file, seed.metainfo()?)?;
        let tracker = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await?;
            let mut request = [0; 8192];
            let n = stream.read(&mut request).await?;
            assert!(request[..n].starts_with(b"GET /announce?"));
            let mut body = b"d8:intervali600e5:peers6:\x7f\x00\x00\x01".to_vec();
            body.extend(port.to_be_bytes());
            body.push(b'e');
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await?;
            stream.write_all(&body).await
        });
        let client = Arc::new(local("target").utp(true).build().await?);
        let router = app(
            client.clone(),
            "test".into(),
            Arc::new(Config::new(
                &client,
                root.path().to_owned(),
                Settings::default(),
            )),
        );
        assert_eq!(call(&router, "/file", &fs::read(file)?).await.status(), 201);
        let job = client.torrents().pop().unwrap();
        timeout(Duration::from_secs(8), tracker).await???;
        timeout(Duration::from_secs(10), job.wait()).await??;
        assert_eq!(fs::read(root.path().join("target/data"))?, data);
        assert!(job.peer_candidates()? > 0);
        assert!(seed.activity()?.incoming > 0);
        assert!(seed.activity()?.requests > 0);
        assert!(seed.status()?.uploaded_bytes >= data.len() as u64);
        assert_eq!(job.info()?.version, ztorrent_rust::Version::V1);
        assert_eq!(
            job.activity()?.trackers,
            [ztorrent_rust::TrackerState::Success]
        );
        let result = inspect::inspect(State(client.clone()), Path(job.info_hash()?))
            .await
            .unwrap();
        assert_eq!(result.0["files"][0][2], data.len());
        assert_eq!(
            result.0["trackers"][0][1],
            tr!("Ответ получен", "Response received")
        );
        let response = router
            .clone()
            .oneshot(
                Request::get(format!("/api/torrents/{}/files/0", job.info_hash()?))
                    .header("authorization", "Bearer test")
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), 200);
        assert_eq!(to_bytes(response.into_body(), data.len()).await?, data);
        drop(router);
        Arc::into_inner(client).unwrap().close().await;
        source.close().await;
        Ok(())
    }
}
