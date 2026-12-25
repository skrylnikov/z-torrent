use std::{collections::BTreeMap, fs, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};
use ztorrent_rust::{Client, Error, Status, Torrent};

use crate::ports::{Check, Forwarding, Network, Probe};
use crate::settings::{self, Settings};
pub enum Command {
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
    serve(client, commands, updates, forward, prefs.utp).await;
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

async fn serve(
    client: Client,
    mut commands: mpsc::UnboundedReceiver<Command>,
    updates: watch::Sender<Snapshot>,
    forward: bool,
    utp: bool,
) {
    let client = Arc::new(client);
    let forwarding = Forwarding::start(&client, forward, utp);
    let mut probe = Check::default();
    let mut checks = JoinSet::new();
    let mut tasks: JoinSet<Result<Torrent, Error>> = JoinSet::new();
    let mut jobs: BTreeMap<usize, Torrent> = client.torrents().into_iter().enumerate().collect();
    let mut next = jobs.len();
    let mut error = None;
    let mut selected = None;
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            Some(result)=checks.join_next(), if !checks.is_empty()=>probe=result.unwrap_or(Check{probe:Probe::Unavailable,..Default::default()}),
            Some(done) = tasks.join_next(), if !tasks.is_empty() => {
                match done {
                    Ok(Ok(job)) => {
                        jobs.insert(next, job);
                        next += 1;
                    }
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
                        Ok(()) => {
                            jobs.remove(&id);
                            if selected.as_ref().is_some_and(|(key, _)| *key == id) {
                                selected = None;
                            }
                        }
                        Err(e) => error = Some(e.to_string()),
                    }
                }
            }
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
        let next = Snapshot {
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
        let task = tokio::spawn(serve(target, rx, updates, false, false));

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
        serve(target, rx, updates, false, false).await;
        let target = open().await?;
        assert!(target.torrents().is_empty());
        assert_eq!(target.statistics().0, totals);
        assert_eq!(fs::read(root.join("target/sample"))?, payload);
        target.close().await;
        source.close().await;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_discovers_seed_via_tracker() -> Result<(), Error> {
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
