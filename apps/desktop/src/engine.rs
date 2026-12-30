pub use extensions::manager::{
    Action as ExtensionAction, Entry as ExtensionEntry, Slot, View as ExtensionView,
    automation::{Automation, Rule},
    media::Kind,
    panel::Panel,
    sidebar::{Icon as SectionIcon, Layout},
};
use std::{fs, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};
use ztorrent_extension_manager as extensions;
use ztorrent_rust::{Client, Error, Status, Torrent};

use crate::ports::{Check, Forwarding, Network, Probe};
use crate::settings::{self, Settings};
pub enum Command {
    #[cfg(target_os = "macos")]
    MediaDuration(String, f64),
    Cover(String, tokio::sync::oneshot::Sender<Option<Vec<u8>>>),
    Extension(
        ExtensionAction,
        tokio::sync::oneshot::Sender<Result<extensions::manager::Reply, String>>,
    ),
    Configure(Settings),
    File(PathBuf),
    FeedItem(usize, usize),
    Magnet(String),
    SearchCatalog(String, bool),
    Subscription(String, String),
    SubscribeRss(String),
    Follow(usize),
    Pause(usize, bool),
    Remove(usize),
    Inspect(Option<usize>),
    CheckPort,
    Clear,
    Quit,
}

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
    pub catalog: (String, Arc<ztorrent_rust::CatalogView>),
    pub subscriptions: Vec<ztorrent_rust::Subscription>,
    pub extensions: ExtensionView,
    pub statistics: ([u64; 2], Vec<[u64; 2]>),
    pub inspector: Option<(
        usize,
        Arc<ztorrent_rust::TorrentInfo>,
        Arc<ztorrent_rust::Activity>,
    )>,
    pub rows: Arc<[(usize, Status, usize)]>,
    pub counts: [usize; 4],
    pub nodes: usize,
    pub port: u16,
    pub network: Network,
    pub pending: usize,
    pub error: Option<String>,
}

pub type Sender = mpsc::UnboundedSender<Command>;

pub async fn run(
    prefs: Settings,
    root: PathBuf,
    commands: mpsc::UnboundedReceiver<Command>,
    updates: watch::Sender<Snapshot>,
) -> Result<(), Error> {
    fs::create_dir_all(&root)?;
    let lock = fs::File::create(root.join("session.lock"))?;
    lock.try_lock().map_err(|_| {
        Error::msg(tr!(
            "Не удалось заблокировать очередь. Проверьте, запущена ли другая копия.",
            "Could not lock the queue. Check for another running instance."
        ))
    })?;
    let downloads = settings::default_dir();
    fs::create_dir_all(&downloads)?;
    let dht_bind = ztorrent_app_core::dht_bind()?;
    let build = |port| {
        ztorrent_app_core::client_builder(prefs.trackers, prefs.webrtc)
            .download_slots(extensions::download_slots())
            .listen(([0u16; 8], port).into())
            .utp(prefs.utp)
            .utp_fast_start(prefs.utp_fast_start)
            .dht(prefs.dht)
            .catalog_mib(prefs.catalog_mib)
            .dht_bind(dht_bind.clone())
            .peer_exchange(prefs.pex)
            .web_seeds(prefs.web_seeds)
            .download_roots(prefs.roots.clone())
            .download_dir(downloads.clone())
            .state_dir(root.join("resume"))
            .build_sqlite()
    };
    let client = match build(prefs.port).await {
        Ok(c) => c,
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::AddrInUse) =>
        {
            build(0).await?
        }
        Err(e) => return Err(e),
    };
    prefs.apply_limits(&client)?;
    client.set_download_dir(&prefs.downloads)?;
    let forward = prefs.auto_forward && client.local_addr().port() == prefs.port;
    serve(client, commands, updates, forward, prefs.utp, root).await;
    Ok(())
}

async fn add(client: Arc<Client>, cmd: Command) -> Result<Torrent, Error> {
    match cmd {
        Command::FeedItem(id, index) => client.add_feed_item(id, index).await,
        Command::File(path) => client.add_file(path).await,
        Command::Magnet(uri) => download_magnet(client.prepare_magnet(uri, None)?).await,
        _ => unreachable!(),
    }
}

async fn download_magnet(lookup: ztorrent_rust::MagnetLookup) -> Result<Torrent, Error> {
    lookup
        .download(Duration::from_secs(120))
        .await
        .map_err(|error| {
            if error.is::<tokio::time::error::Elapsed>() {
                Error::msg(tr!(
                    "Не удалось получить метаданные за 2 минуты",
                    "Metadata request timed out after 2 minutes"
                ))
            } else {
                error
            }
        })
}

async fn media_server(
    player: std::sync::Weak<extensions::manager::media::Player>,
) -> Result<String, Error> {
    use axum::{
        Router,
        extract::Path,
        http::{HeaderMap, Method, StatusCode},
        routing::get,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let end = player.clone();
    #[cfg(any(test, not(target_os = "macos")))]
    let hints = player.clone();
    let router = Router::new().route(
        "/media/{token}",
        get(
            move |Path(token): Path<String>, method: Method, headers: HeaderMap| {
                let player = player.clone();
                async move {
                    let player = player.upgrade().ok_or(StatusCode::GONE)?;
                    player.serve(&token, method, headers)
                }
            },
        ),
    );
    #[cfg(any(test, not(target_os = "macos")))]
    let router = {
        let page = || async {
            let policy = concat!(
                "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; ",
                "media-src 'self'; connect-src 'self'; frame-ancestors 'none'"
            );
            (
                [
                    ("cache-control", "no-store"),
                    ("referrer-policy", "no-referrer"),
                    ("content-security-policy", policy),
                ],
                axum::response::Html(include_str!("player.html")),
            )
        };
        let duration = move |Path(token): Path<String>, headers: HeaderMap| {
            let hints = hints.clone();
            async move {
                let Some(seconds) = headers
                    .get("x-media-seconds")
                    .and_then(|v| v.to_str().ok()?.parse().ok())
                else {
                    return StatusCode::BAD_REQUEST;
                };
                if hints
                    .upgrade()
                    .is_some_and(|p| p.set_duration(&token, seconds))
                {
                    StatusCode::NO_CONTENT
                } else {
                    StatusCode::NOT_FOUND
                }
            }
        };
        router
            .route("/player", get(page))
            .route("/media/{token}/duration", axum::routing::post(duration))
    };
    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                while end.strong_count() > 0 {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            })
            .await;
    });
    Ok(base)
}

async fn serve(
    client: Client,
    mut commands: mpsc::UnboundedReceiver<Command>,
    updates: watch::Sender<Snapshot>,
    forward: bool,
    utp: bool,
    root: PathBuf,
) {
    let client = Arc::new(client);
    let mut manager = extensions::manager::Manager::new(&root);
    manager.restore(&client).await;
    let player = manager.player.clone();
    let manager = Arc::new(tokio::sync::Mutex::new(manager));
    let mut changes = JoinSet::new();
    changes.spawn(extensions::manager::Manager::background(
        manager.clone(),
        client.clone(),
    ));
    let playback = Arc::new(tokio::sync::OnceCell::new());
    let mut extensions = manager.lock().await.view();
    let forwarding = Forwarding::start(&client, forward, utp);
    let mut probe = Check::default();
    let mut checks = JoinSet::new();
    let mut network_restarts = client.network_restarts();
    let mut tasks: JoinSet<Result<(), Error>> = JoinSet::new();
    let mut catalog = Snapshot::default().catalog;
    let mut catalog_query = String::new();
    let mut browsing = false;
    let mut refresh_catalog = None;
    let mut error = None;
    match client.interrupted_magnets() {
        Ok(lookups) => {
            for lookup in lookups {
                tasks.spawn(async move { download_magnet(lookup).await.map(drop) });
            }
        }
        Err(e) => error = Some(e.to_string()),
    }
    let mut selected = None;
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if refresh_catalog.is_some_and(|at| tokio::time::Instant::now() >= at) {
                    match client.catalog_view(catalog_query.clone()).await {
                        Ok(view) => catalog = (catalog_query.clone(), Arc::new(view)),
                        Err(e) => error = Some(e.to_string()),
                    }
                    refresh_catalog = browsing.then(|| tokio::time::Instant::now()+Duration::from_secs(30));
                }
            }
            Some(_) = changes.join_next(), if !changes.is_empty()=>{}
            Some(result)=checks.join_next(), if !checks.is_empty()=>probe=result.unwrap_or(Check{probe:Probe::Unavailable,..Default::default()}),
            Some(done) = tasks.join_next(), if !tasks.is_empty() => {
                match done {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => error = Some(format!("{e}")),
                    Err(e) => error = Some(e.to_string()),
                }
            }
            cmd = commands.recv() => match cmd {
                None | Some(Command::Quit) => break,
                Some(Command::Inspect(id)) => {
                    selected = id.and_then(|id| match client.torrent(id)?.info() {
                        Ok(info) => Some((id, Arc::new(info))),
                        Err(e) => {
                            error = Some(e.to_string());
                            None
                        }
                    });
                }
                Some(Command::CheckPort)=>if checks.is_empty(){
                    probe=Check{probe:Probe::Checking,..Default::default()};
                    checks.spawn(crate::ports::check_tcp(client.local_addr().port()));
                },
                #[cfg(target_os = "macos")]
                Some(Command::MediaDuration(url, seconds)) => {
                    if let Some((_,token))=url.rsplit_once('/') { player.set_duration(token, seconds); }
                }
                Some(Command::Cover(token,reply))=>{
                    let source=player.artwork(&token);
                    changes.spawn(async move{
                        if let Some(source)=source && !reply.is_closed(){let _=reply.send(source.load().await);}
                    });
                }
                Some(Command::Extension(action,reply))=>{
                    let manager=manager.clone();
                    let playback=playback.clone();
                    let player=Arc::downgrade(&player);
                    let client=client.clone();
                    changes.spawn(async move{
                        let result=async {
                            let mut reply=manager.lock().await.apply(&client,action).await?;

                            if !reply.tracks.is_empty(){
                                let base=playback.get_or_try_init(||media_server(player)).await?;
                                for t in &mut reply.tracks{t.url.insert_str(0,base);}
                            }
                            Ok::<_,Error>(reply)
                        }.await;
                        let _=reply.send(result.map_err(|e|e.to_string()));
                    });
                }
                Some(Command::Clear) => error = None,
                Some(Command::Configure(prefs)) => {
                    if let Err(e) = prefs.apply_limits(&client).and_then(|_|client.set_download_dir(&prefs.downloads)) {
                        error = Some(e.to_string());
                    }
                }
                Some(cmd @ (Command::File(_) | Command::Magnet(_) | Command::FeedItem(..))) => {
                    let client=client.clone();
                    tasks.spawn(async move{add(client,cmd).await.map(drop)});
                }
                Some(Command::SearchCatalog(query,active))=>{
                    browsing = active;
                    refresh_catalog = ((active || !query.is_empty()) && query.len()<=1024).then(tokio::time::Instant::now);
                    catalog_query = query;
                    if refresh_catalog.is_none() { catalog=Default::default(); }
                }
                Some(Command::SubscribeRss(url))=>{
                    let client=client.clone();
                    tasks.spawn(async move{client.subscribe_rss(&url).await});
                }
                Some(Command::Follow(id))=>{
                    let client=client.clone();
                    tasks.spawn(async move{client.follow_updates(id).await});
                }
                Some(Command::Subscription(id,action))=>{
                    let client=client.clone();
                    tasks.spawn(async move{client.subscription_action(&id,&action).await});
                }
                Some(Command::Pause(id, pause)) => if let Some(job) = client.torrent(id) {
                    let result = if pause { job.pause().await } else { job.resume().await };
                    if let Err(e) = result { error = Some(e.to_string()); }
                }
                Some(Command::Remove(id)) => if let Some(job) = client.torrent(id) {
                    match job.remove().await {
                        Ok(()) => {}
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
        }
        let mut rows: Vec<_> = client
            .queue_snapshot()
            .map(|entry| (entry.session_id, entry.status, entry.candidates))
            .collect();
        rows.sort_unstable_by_key(|row| std::cmp::Reverse(row.0));
        if selected
            .as_ref()
            .is_some_and(|(id, _)| client.torrent(*id).is_none())
        {
            selected = None;
        }
        let mut counts = [rows.len(), 0, 0, 0];
        for (_, status, _) in &rows {
            counts[crate::category(status)] += 1;
        }
        let inspector = selected.as_ref().and_then(|(id, info)| {
            client
                .torrent(*id)?
                .activity()
                .map(|activity| (*id, info.clone(), Arc::new(activity)))
                .map_err(|e| error = Some(e.to_string()))
                .ok()
        });
        if let Ok(m) = manager.try_lock() {
            extensions = m.view();
        }
        let current = client.network_restarts();
        if current != network_restarts {
            network_restarts = current;
            checks.shutdown().await;
            probe = Check::default();
        }
        let next = Snapshot {
            catalog: catalog.clone(),
            subscriptions: client.subscriptions(),
            extensions: extensions.clone(),
            statistics: client.statistics(),
            inspector,
            rows: rows.into(),
            counts,
            nodes: client.dht_nodes().unwrap_or_default(),
            port: client.local_addr().port(),
            network: forwarding.snapshot(&client, probe),
            pending: tasks.len(),
            error: error.clone(),
        };
        updates.send_if_modified(|old| {
            if *old == next {
                return false;
            }
            *old = next;
            true
        });
    }
    changes.shutdown().await;
    manager.lock().await.shutdown().await;
    checks.shutdown().await;
    forwarding.shutdown().await;
    tasks.shutdown().await;
    if let Err(error) = client.shutdown().await {
        eprintln!("closing torrent session: {error:#}");
    }
}

#[cfg(test)]
mod tests;
