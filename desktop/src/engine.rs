#[path = "../../extensions/bridge.rs"]
mod extensions;
pub use extensions::manager::{
    Action as ExtensionAction, Entry as ExtensionEntry, Slot, View as ExtensionView,
    automation::{Automation, Rule},
    media::Kind,
    panel::Panel,
    sidebar::{Icon as SectionIcon, Layout},
};
use std::{collections::BTreeMap, fs, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};
use ztorrent_rust::{Client, Error, Status, Torrent};

use crate::ports::{Check, Forwarding, Network, Probe};
use crate::settings::{self, Settings};
pub enum Command {
    Cover(String, tokio::sync::oneshot::Sender<Option<Vec<u8>>>),
    Extension(
        ExtensionAction,
        tokio::sync::oneshot::Sender<Result<extensions::manager::Reply, String>>,
    ),
    Configure(Settings),
    File(PathBuf),
    Magnet(String),
    Pause(usize, bool),
    Remove(usize),
    Inspect(Option<usize>),
    CheckPort,
    Clear,
    Quit,
}

#[derive(Clone, Default, PartialEq)]
pub struct Snapshot {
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
    let build = |port| {
        Client::builder()
            .download_slots(extensions::download_slots())
            .listen(([0u16; 8], port).into())
            .utp(prefs.utp)
            .trackers(prefs.trackers)
            .dht(prefs.dht)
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
        Command::File(path) => client.add_file(path).await,
        Command::Magnet(uri) => {
            tokio::time::timeout(Duration::from_secs(120), client.add(uri.as_str()))
                .await
                .map_err(|_| {
                    Error::msg(tr!(
                        "Не удалось получить метаданные за 2 минуты",
                        "Metadata request timed out after 2 minutes"
                    ))
                })?
        }
        _ => unreachable!(),
    }
}

async fn media_server(
    manager: std::sync::Weak<tokio::sync::Mutex<extensions::manager::Manager>>,
) -> Result<String, Error> {
    use axum::{
        Router,
        extract::Path,
        http::{HeaderMap, Method, StatusCode},
        routing::get,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let end = manager.clone();
    let router = Router::new().route(
        "/media/{token}",
        get(
            move |Path(token): Path<String>, method: Method, headers: HeaderMap| {
                let manager = manager.clone();
                async move {
                    let manager = manager.upgrade().ok_or(StatusCode::GONE)?;
                    manager.lock().await.player.serve(&token, method, headers)
                }
            },
        ),
    );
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
    let manager = Arc::new(tokio::sync::Mutex::new(extensions::manager::Manager::new(
        &root,
    )));
    manager.lock().await.restore(&client).await;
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
    let mut tasks: JoinSet<Result<Torrent, Error>> = JoinSet::new();
    let queue = || {
        client
            .torrents()
            .into_iter()
            .map(|t| (t.session_id(), t))
            .collect::<BTreeMap<_, _>>()
    };
    let mut jobs = queue();
    let mut error = None;
    let mut selected = None;
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            _ = tick.tick() => {}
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
                    selected = id.and_then(|id| match jobs.get(&id)?.info() {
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
                Some(Command::Cover(token,reply))=>{
                    let manager=manager.clone();
                    changes.spawn(async move{
                        let source=manager.lock().await.player.artwork(&token);
                        if let Some(source)=source && !reply.is_closed(){let _=reply.send(source.load().await);}
                    });
                }
                Some(Command::Extension(action,reply))=>{
                    let manager=manager.clone();
                    let playback=playback.clone();
                    let client=client.clone();
                    changes.spawn(async move{
                        let result=async {
                            let mut reply=manager.lock().await.apply(&client,action).await?;

                            if !reply.tracks.is_empty(){
                                let base=playback.get_or_try_init(||media_server(Arc::downgrade(&manager))).await?;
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
                Some(cmd @ (Command::File(_) | Command::Magnet(_))) => {
                    tasks.spawn(add(client.clone(), cmd));
                }
                Some(Command::Pause(id, pause)) => if let Some(job) = jobs.get(&id) {
                    let result = if pause { job.pause().await } else { job.resume().await };
                    if let Err(e) = result { error = Some(e.to_string()); }
                }
                Some(Command::Remove(id)) => if let Some(job) = jobs.get(&id) {
                    match job.remove().await {
                        Ok(()) => {}
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
        }
        jobs = queue();
        if selected
            .as_ref()
            .is_some_and(|(key, _)| !jobs.contains_key(key))
        {
            selected = None;
        }
        let rows: Vec<_> = jobs
            .iter()
            .rev()
            .filter_map(|(&id, job)| match job.status() {
                Ok(s) => Some((id, s, job.peer_candidates().unwrap_or_default())),
                Err(e) => {
                    error = Some(e.to_string());
                    None
                }
            })
            .collect();
        let mut counts = [rows.len(), 0, 0, 0];
        for (_, status, _) in &rows {
            counts[crate::category(status)] += 1;
        }
        let inspector = selected.as_ref().and_then(|(id, info)| {
            jobs.get(id)?
                .activity()
                .map(|activity| (*id, info.clone(), Arc::new(activity)))
                .map_err(|e| error = Some(e.to_string()))
                .ok()
        });
        if let Ok(m) = manager.try_lock() {
            extensions = m.view();
        }
        let next = Snapshot {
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
    if let Ok(client) = Arc::try_unwrap(client) {
        client.close().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[tokio::test]
    #[ignore = "requires extensions/build.sh and no ZT_EXTENSION_HOST"]
    async fn managed_extension() -> Result<(), Error> {
        use ExtensionAction::*;
        let dir = tempfile::tempdir()?;
        let client = Client::builder()
            .download_dir(dir.path())
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .trackers(false)
            .build()
            .await?;
        let album = dir.path().join("panel-sample");
        fs::create_dir(&album)?;
        for n in 0..97 {
            fs::write(album.join(format!("track-{n:02}.mp3")), b"sample")?;
        }
        image::RgbImage::new(120, 120).save(album.join("cover.png"))?;
        image::RgbImage::new(120, 180).save(album.join("poster.jpg"))?;
        fs::write(album.join("movie.mp4"), b"sample")?;
        let _seed = client.seed("panel-sample").await?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (updates, _state) = watch::channel(Snapshot::default());
        let task = tokio::spawn(serve(
            client,
            rx,
            updates,
            false,
            false,
            dir.path().to_owned(),
        ));
        let apply = async |action| {
            let (reply, result) = tokio::sync::oneshot::channel();
            tx.send(Command::Extension(action, reply)).unwrap();
            timeout(Duration::from_secs(10), result)
                .await
                .unwrap()
                .unwrap()
                .unwrap()
        };
        let id = String::from("dev.ztorrent.transmission");
        let port = std::net::TcpListener::bind("127.0.0.1:0")?
            .local_addr()?
            .port();
        apply(InstallTransmission).await;
        apply(Configure {
            id: id.clone(),
            port,
            writable: false,
            delete: false,
        })
        .await;
        apply(Enable { id: id.clone() }).await;
        let password = apply(Password { id: id.clone() }).await.password.unwrap();
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()?
            .get(format!("http://127.0.0.1:{port}/transmission/rpc"))
            .basic_auth("ztorrent", Some(password))
            .send()
            .await?;
        assert_eq!(response.status(), 409);
        apply(Disable { id: id.clone() }).await;
        apply(Remove { id }).await;
        let bytes = fs::read("../extensions/target/release/queue-panel.zext")?;
        apply(Import(bytes)).await;
        let id = String::from("dev.ztorrent.queue");
        apply(Enable { id: id.clone() }).await;
        let view = apply(ExtensionAction::Panel {
            section: Some("queue".into()),
            kind: Kind::All,
            page: 0,
            id: id.clone(),
            language: "ru".into(),
        })
        .await
        .panel
        .unwrap();
        assert_eq!(view.title, "Очередь загрузок");
        assert_eq!(view.rows[1].label, "panel-sample");
        assert_eq!(view.rows[1].progress, Some(100));
        apply(Disable { id: id.clone() }).await;
        apply(Remove { id }).await;
        for (install, key) in [
            (InstallDiskAnalyzer, "disk"),
            (InstallRatioMonitor, "ratio"),
            (InstallAutoCleaner, "cleaner"),
            (InstallWatchFolder, "watch"),
            (InstallTorrentDashboard, "dashboard"),
        ] {
            apply(install).await;
            let id = format!("dev.ztorrent.{key}");
            apply(Enable { id: id.clone() }).await;
            if key == "watch" {
                apply(WatchPath {
                    id: id.clone(),
                    folder: Some(dir.path().to_owned()),
                })
                .await;
            }
            if key == "cleaner" {
                apply(Cleaner {
                    id: id.clone(),
                    automatic: false,
                    confirmed: false,
                    rule: Rule {
                        ratio: 175,
                        ratio_enabled: true,
                        hours: 72,
                        hours_enabled: true,
                        any: true,
                        files: false,
                    },
                })
                .await;
            }
            let panel = apply(Panel {
                id: id.clone(),
                section: Some(key.into()),
                language: "en".into(),
                kind: Kind::All,
                page: 0,
            })
            .await
            .panel
            .unwrap();
            if key == "disk" {
                assert!(
                    panel
                        .rows
                        .iter()
                        .any(|r| r.label == "Music" && r.value == "582 B")
                );
                assert!(
                    panel
                        .rows
                        .iter()
                        .any(|r| r.label == "Video" && r.value == "6 B")
                );
                assert!(
                    panel
                        .rows
                        .iter()
                        .any(|r| r.label == "panel-sample" && r.progress == Some(100))
                );
            } else if key == "watch" {
                assert!(panel.rows[0].value.starts_with('/') || cfg!(windows));
            } else if key == "cleaner" {
                assert_eq!(panel.rows[0].value, "Preview");
                assert_eq!(panel.rows[1].value, "Ratio ≥ 1.75 or Seeding ≥ 72 h");
            } else if key == "dashboard" {
                assert_eq!(panel.rows[0].value, "1");
            } else {
                assert_eq!(panel.rows[0].value, "—");
                assert_eq!(panel.rows[2].value, "1");
            }
            apply(Disable { id: id.clone() }).await;
            apply(Remove { id }).await;
        }
        apply(InstallMediaPlayer).await;
        let id = String::from("dev.ztorrent.media");
        apply(Enable { id: id.clone() }).await;
        let reply = apply(ExtensionAction::Panel {
            section: Some("music".into()),
            kind: Kind::All,
            page: 0,
            id: id.clone(),
            language: "en".into(),
        })
        .await;
        assert!(reply.more);
        assert_eq!(reply.tracks.len(), 16);
        for page in 1..6 {
            let page = apply(ExtensionAction::Panel {
                section: Some("music".into()),
                kind: Kind::All,
                page,
                id: id.clone(),
                language: "en".into(),
            })
            .await;
            assert_eq!(page.tracks.len(), 16);
        }
        let last = apply(ExtensionAction::Panel {
            section: Some("music".into()),
            kind: Kind::All,
            page: 6,
            id: id.clone(),
            language: "en".into(),
        })
        .await;
        assert!(!last.more);
        assert_eq!(last.tracks.len(), 1);
        let video = apply(ExtensionAction::Panel {
            section: Some("movies".into()),
            kind: Kind::All,
            page: 0,
            id: id.clone(),
            language: "en".into(),
        })
        .await;
        assert_eq!(video.tracks.len(), 1);
        for (track, square) in [(&reply.tracks[0], true), (&video.tracks[0], false)] {
            let (reply, rx) = tokio::sync::oneshot::channel();
            tx.send(Command::Cover(
                track.url.rsplit('/').next().unwrap().into(),
                reply,
            ))
            .unwrap();
            let cover = image::load_from_memory(&rx.await?.unwrap())?;
            assert_eq!(cover.width() == cover.height(), square);
        }
        let url = &reply.tracks[0].url;
        let http = reqwest::Client::builder().no_proxy().build()?;
        let response = http.get(url).header("Range", "bytes=1-3").send().await?;
        assert_eq!(response.status(), 206);
        assert_eq!(response.bytes().await?.as_ref(), b"amp");
        apply(Disable { id: id.clone() }).await;
        assert_eq!(http.get(url).send().await?.status(), 404);
        apply(Remove { id }).await;
        apply(RemoveRuntime).await;
        tx.send(Command::Quit).unwrap();
        task.await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "requires a built Extension Host and transmission.zext (extensions/README.md)"]
    async fn extension_queue() -> Result<(), Error> {
        let dir = tempfile::tempdir()?;
        let client = Client::builder()
            .download_dir(dir.path())
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .trackers(true)
            .build()
            .await?;
        fs::write(dir.path().join("desktop-sample"), b"sample")?;
        let seed = client.seed("desktop-sample").await?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (updates, mut state) = watch::channel(Snapshot::default());
        let task = tokio::spawn(serve(
            client,
            rx,
            updates,
            false,
            false,
            dir.path().to_owned(),
        ));
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .no_proxy()
            .build()?;
        let address: std::net::SocketAddr = std::env::var("ZT_EXTENSION_BIND")?.parse()?;
        assert!(address.ip().is_loopback());
        let url = format!("http://{address}/transmission/rpc");
        let password = std::env::var("ZT_EXTENSION_PASSWORD")?;
        let challenge = timeout(Duration::from_secs(5), async {
            loop {
                match http
                    .get(&url)
                    .basic_auth("ztorrent", Some(&password))
                    .send()
                    .await
                {
                    Err(e) if e.is_connect() => tokio::time::sleep(Duration::from_millis(50)).await,
                    response => break response,
                }
            }
        })
        .await??;
        assert_eq!(challenge.status(), 409);
        let key = "x-transmission-session-id";
        let reply = http
            .post(&url)
            .basic_auth("ztorrent", Some(&password))
            .header(key, challenge.headers()[key].clone())
            .body(r#"{"method":"torrent-get"}"#)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        let response: serde_json::Value = serde_json::from_slice(&reply)?;
        assert_eq!(
            response["arguments"]["torrents"][0]["hashString"],
            seed.info_hash()?
        );
        if std::env::var("ZT_EXTENSION_WRITE").as_deref() == Ok("1") {
            let source = Client::builder()
                .download_dir(dir.path().join("source"))
                .listen(([127, 0, 0, 1], 0).into())
                .dht(false)
                .trackers(false)
                .build()
                .await?;
            fs::write(
                dir.path().join("source/local-data"),
                b"local magnet payload",
            )?;
            let local = source.seed("local-data").await?;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let magnet = format!(
                "magnet:?xt=urn:btih:{}&tr=http://{}/announce",
                local.info_hash()?,
                listener.local_addr()?
            );
            let tracker = announce_once(listener, source.local_addr().port());
            let args = serde_json::json!({"filename":magnet,"labels":["sonarr"]});
            let body = serde_json::json!({"method":"torrent-add","arguments":args});
            let reply = http
                .post(&url)
                .basic_auth("ztorrent", Some(&password))
                .header(key, challenge.headers()[key].clone())
                .body(body.to_string())
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            let response: serde_json::Value = serde_json::from_slice(&reply)?;
            assert_eq!(response["result"], "success", "{response}");
            timeout(Duration::from_secs(5), tracker).await???;
            assert_eq!(
                response["arguments"]["torrent-added"]["hashString"],
                local.info_hash()?
            );
            let id = response["arguments"]["torrent-added"]["id"]
                .as_u64()
                .unwrap() as usize;
            timeout(
                Duration::from_secs(5),
                state.wait_for(|s| {
                    s.rows
                        .iter()
                        .any(|(key, status, _)| *key == id && status.finished)
                }),
            )
            .await??;
            assert_eq!(
                fs::read(dir.path().join("local-data"))?,
                b"local magnet payload"
            );
            source.close().await;
            tx.send(Command::Remove(id)).unwrap();
            timeout(
                Duration::from_secs(5),
                state.wait_for(|s| s.rows.len() == 1),
            )
            .await??;
        }
        tx.send(Command::Quit).unwrap();
        task.await?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn transfer_restore_remove() -> Result<(), Error> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let local = |name: &str| {
            Client::builder()
                .download_dir(root.join(name))
                .listen(([127, 0, 0, 1], 0).into())
                .dht(false)
                .trackers(false)
        };
        let source = local("source").build().await?;
        let payload = vec![42u8; 524305];
        fs::write(root.join("source/sample"), &payload)?;
        let seed = source.seed("sample").await?;
        let open = || local("target").state_dir(root.join("state")).build_sqlite();
        let target = open().await?;
        let path = root.join("sample.torrent");
        fs::write(&path, seed.metainfo()?)?;
        let job = target.add_file(path).await?;
        // Only the seed knows the downloader address.
        seed.add_peer(target.local_addr()).await?;
        let (tx, rx) = mpsc::unbounded_channel();
        let (updates, mut state) = watch::channel(Snapshot::default());
        let task = tokio::spawn(serve(target, rx, updates, false, false, root.to_owned()));

        timeout(Duration::from_secs(20), job.wait()).await??;
        assert_eq!(fs::read(root.join("target/sample"))?, payload);
        assert!(seed.status()?.uploaded_bytes > 0);
        let activity = seed.activity()?;
        assert!(
            activity.outgoing > 0
                && activity.interested > 0
                && activity.requests > activity.rejected
        );
        assert_eq!(activity.read_errors, 0);
        tx.send(Command::Inspect(Some(0))).unwrap();
        tx.send(Command::Pause(0, true)).unwrap();
        timeout(
            Duration::from_secs(5),
            state.wait_for(|s| s.rows.iter().any(|(_, r, _)| r.paused && r.finished)),
        )
        .await??;
        {
            let snapshot = state.borrow();
            let (_, info, activity) = snapshot.inspector.as_ref().unwrap();
            assert_eq!(activity.verified_bytes, [payload.len()]);
            assert_eq!(info.files[0].length, payload.len());
            assert_eq!(
                snapshot.rows[0].1.folder,
                root.join("target").canonicalize()?
            );
        }
        assert_eq!(state.borrow().counts, [1, 0, 0, 1]);
        tx.send(Command::Quit).unwrap();
        task.await?;
        let target = open().await?;
        assert!(target.torrents()[0].status()?.paused);
        let totals = target.statistics().0;
        assert!(totals[0] >= payload.len() as u64);
        assert_eq!(target.torrents()[0].status()?.lifetime, totals);
        let (tx, rx) = mpsc::unbounded_channel();
        let (updates, _) = watch::channel(Snapshot::default());
        tx.send(Command::Remove(0)).unwrap();
        tx.send(Command::Quit).unwrap();
        serve(target, rx, updates, false, false, root.to_owned()).await;
        let target = open().await?;
        assert!(target.torrents().is_empty());
        assert_eq!(target.statistics().0, totals);
        assert_eq!(fs::read(root.join("target/sample"))?, payload);
        target.close().await;
        source.close().await;
        Ok(())
    }

    fn announce_once(
        listener: tokio::net::TcpListener,
        port: u16,
    ) -> tokio::task::JoinHandle<std::io::Result<()>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        tokio::spawn(async move {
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
        })
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_discovers_seed_via_tracker() -> Result<(), Error> {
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
        let tracker = announce_once(listener, port);
        let client = Arc::new(local("target").utp(true).build().await?);
        let job = add(client.clone(), Command::File(file)).await?;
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
        Arc::into_inner(client).unwrap().close().await;
        source.close().await;
        Ok(())
    }

    #[tokio::test]
    async fn distinguish_empty_announce_from_rejection() -> Result<(), Error> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use ztorrent_rust::TrackerState;
        let dir = tempfile::tempdir()?;
        let client = Client::builder()
            .download_dir(dir.path())
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .build()
            .await?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", listener.local_addr()?);
        fs::write(dir.path().join("data"), b"example")?;
        let job = client
            .seed_with(
                "data",
                ztorrent_rust::Version::V1,
                vec![
                    format!("{base}/empty"),
                    format!("{base}/failure"),
                    format!("{base}/html"),
                ],
            )
            .await?;
        timeout(Duration::from_secs(5), async {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await?;
                let mut request = [0; 8192];
                let n = stream.read(&mut request).await?;
                assert!(n >= 10);
                let body = if request.starts_with(b"GET /empty") {
                    "d8:intervali600e5:peers0:e"
                } else if request.starts_with(b"GET /html") {
                    "<!DOCTYPE html><html></html>"
                } else {
                    "d14:failure reason6:deniede"
                };
                stream
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                        .as_bytes(),
                    )
                    .await?;
                stream.shutdown().await?;
            }
            while job.activity()?.trackers.contains(&TrackerState::Waiting) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Ok::<_, Error>(())
        })
        .await??;
        assert_eq!(
            job.activity()?.trackers,
            [
                TrackerState::Success,
                TrackerState::Failed(ztorrent_rust::TrackerFailure::Rejected),
                TrackerState::Failed(ztorrent_rust::TrackerFailure::Html)
            ]
        );
        job.pause().await?;
        assert_eq!(job.activity()?.trackers, [TrackerState::Paused; 3]);
        client.close().await;
        Ok(())
    }
}
