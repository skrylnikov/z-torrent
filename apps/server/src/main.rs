use ztorrent_extension_manager as extensions;
macro_rules! tr {
    ($ru:literal, $en:literal) => {
        if crate::russian() { $ru } else { $en }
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
use tokio::signal;
#[cfg(test)]
use tokio::time::timeout;
use tower_http::services::ServeDir;
use ztorrent_rust::Client;

use ztorrent_app_core::diagnostics;
mod inspect;
mod rss;
use ztorrent_app_core::ports;
mod settings;
use settings::{Config, Settings};

type Session = State<Arc<Client>>;
type Failure = (StatusCode, String);

mod extension_api;
mod media;
mod torrents;
fn app(client: Arc<Client>, password: String, config: Arc<Config>) -> Router {
    let token = format!("Bearer {password}");
    Router::new()
        .route("/api/torrents", get(torrents::list))
        .route(
            "/api/torrents/{kind}",
            post(torrents::add).get(inspect::inspect),
        )
        .route(
            "/api/settings",
            get(settings::get_settings).post(settings::save),
        )
        .route("/api/torrents/{id}/feed/{index}", post(torrents::feed_item))
        .route("/api/torrents/{id}/files/{index}", get(inspect::download))
        .route(
            "/api/extensions",
            get(extension_api::extension_list).post(extension_api::extension_action),
        )
        .route(
            "/api/extensions/package",
            post(extension_api::extension_upload).layer(DefaultBodyLimit::max(10 << 20)),
        )
        .route("/api/media/duration", post(media::duration))
        .route(
            "/api/catalog",
            post(torrents::catalog).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/catalog/view",
            post(torrents::catalog_view).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/api/catalog.rss",
            get(rss::feed)
                .post(rss::feed)
                .layer(DefaultBodyLimit::max(1024)),
        )
        .route("/api/probe", post(settings::probe))
        .route(
            "/api/subscriptions/{id}/{action}",
            post(torrents::subscription),
        )
        .route("/api/torrents/{id}/{action}", post(torrents::change))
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
        .route("/media/{token}", get(media::playback))
        .route("/media/{token}/cover", get(media::artwork))
        .layer(axum::Extension(config))
        .fallback_service(ServeDir::new("web/dist"))
        .with_state(client)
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
        ztorrent_app_core::client_builder(p.trackers, p.webrtc)
            .download_slots(extensions::download_slots())
            .listen(([0, 0, 0, 0], p.port).into())
            .utp(p.utp)
            .utp_fast_start(p.utp_fast_start)
            .dht(p.dht)
            .catalog_mib(p.catalog_mib)
            .dht_bind(ztorrent_app_core::dht_bind()?)
            .dht_contacts(contacts)
            .peer_exchange(p.pex)
            .web_seeds(p.web_seeds)
            .download_dir(root.join("downloads"))
            .state_dir(root.join("resume"))
            .build_sqlite()
            .await?,
    );
    p.apply(&root, &client)?;
    let mut lookups = tokio::task::JoinSet::new();
    for lookup in client.interrupted_magnets()? {
        lookups.spawn(async move {
            if let Err(e) = lookup.download(Duration::from_secs(120)).await {
                eprintln!("Restoring magnet: {e}");
            }
        });
    }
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
    lookups.shutdown().await;
    background.abort();
    let _ = background.await;
    config.extensions.lock().await.shutdown().await;
    if let Some(c) = Arc::into_inner(config) {
        c.forwarding.shutdown().await;
    }
    client.shutdown().await?;
    Ok(result?)
}

#[cfg(test)]
mod tests;
