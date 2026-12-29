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
    apply(Install {
        id: "dev.ztorrent.transmission".into(),
    })
    .await;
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
    let bytes = fs::read("../../extensions/target/release/queue-panel.zext")?;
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
        (
            Install {
                id: "dev.ztorrent.disk".into(),
            },
            "disk",
        ),
        (
            Install {
                id: "dev.ztorrent.ratio".into(),
            },
            "ratio",
        ),
        (
            Install {
                id: "dev.ztorrent.cleaner".into(),
            },
            "cleaner",
        ),
        (
            Install {
                id: "dev.ztorrent.watch".into(),
            },
            "watch",
        ),
        (
            Install {
                id: "dev.ztorrent.dashboard".into(),
            },
            "dashboard",
        ),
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
    apply(Install {
        id: "dev.ztorrent.media".into(),
    })
    .await;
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
    let (base, _) = url.split_once("/media/").unwrap();
    let page = http.get(format!("{base}/player")).send().await?;
    assert_eq!(page.status(), 200);
    assert!(page.text().await?.contains("ondurationchange"));
    let hint = format!("{url}/duration");
    assert_eq!(
        http.post(&hint)
            .header("x-media-seconds", "1")
            .send()
            .await?
            .status(),
        204
    );
    assert_eq!(
        http.post(&hint)
            .header("x-media-seconds", "NaN")
            .send()
            .await?
            .status(),
        404
    );
    let response = http.get(url).header("Range", "bytes=1-3").send().await?;
    assert_eq!(response.status(), 206);
    assert_eq!(response.bytes().await?.as_ref(), b"amp");
    apply(Disable { id: id.clone() }).await;
    assert_eq!(http.get(url).send().await?.status(), 404);
    assert_eq!(
        http.post(&hint)
            .header("x-media-seconds", "1")
            .send()
            .await?
            .status(),
        404
    );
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
        activity.outgoing > 0 && activity.interested > 0 && activity.requests > activity.rejected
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
                format!("{base}/failure"),
                format!("{base}/html"),
                format!("{base}/empty"),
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
            TrackerState::Failed(ztorrent_rust::TrackerFailure::Rejected),
            TrackerState::Failed(ztorrent_rust::TrackerFailure::Html),
            TrackerState::Success,
        ]
    );
    job.pause().await?;
    assert_eq!(job.activity()?.trackers, [TrackerState::Paused; 3]);
    client.close().await;
    Ok(())
}

#[tokio::test]
async fn queue_is_newest_first_after_removal() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let client = Client::builder()
        .download_dir(dir.path())
        .listen(([127, 0, 0, 1], 0).into())
        .dht(false)
        .trackers(false)
        .build()
        .await?;
    let mut ids = Vec::new();
    for name in ["first", "middle", "last"] {
        fs::write(dir.path().join(name), name)?;
        ids.push(client.seed(name).await?.session_id());
    }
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
    timeout(
        Duration::from_secs(5),
        state.wait_for(|s| s.rows.len() == 3),
    )
    .await??;
    tx.send(Command::Remove(ids[1])).unwrap();
    timeout(
        Duration::from_secs(5),
        state.wait_for(|s| s.rows.len() == 2),
    )
    .await??;
    let actual: Vec<_> = state.borrow().rows.iter().map(|row| row.0).collect();
    assert_eq!(actual, [ids[2], ids[0]]);
    tx.send(Command::Quit).unwrap();
    task.await?;
    Ok(())
}

#[tokio::test]
async fn interrupted_magnet_restores_only_in_original_folder() -> Result<(), Error> {
    let dir = tempfile::tempdir()?;
    let local = |name: &str| {
        Client::builder()
            .download_dir(dir.path().join(name))
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
    };
    let source = local("source").trackers(false).build().await?;
    fs::write(dir.path().join("source/data"), b"after restart")?;
    let seed = source.seed("data").await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let uri = format!(
        "{}&tr=http://{}/announce",
        seed.magnet()?,
        listener.local_addr()?
    );
    let open = || {
        local("target")
            .state_dir(dir.path().join("state"))
            .build_sqlite()
    };
    let client = Arc::new(open().await?);
    let task = tokio::spawn(add(client.clone(), Command::Magnet(uri)));
    let (stream, _) = timeout(Duration::from_secs(5), listener.accept()).await??;
    task.abort();
    assert!(matches!(task.await,Err(e) if e.is_cancelled()));
    drop(stream);
    client.shutdown().await?;
    drop(client);
    let client = open().await?;
    client.set_download_dir(dir.path().join("source"))?;
    assert!(client.interrupted_magnets()?.is_empty());
    client.set_download_dir(dir.path().join("target"))?;
    let mut lookups = client.interrupted_magnets()?;
    assert_eq!(lookups.len(), 1);
    let tracker = announce_once(listener, source.local_addr().port());
    let job = timeout(
        Duration::from_secs(6),
        download_magnet(lookups.pop().unwrap()),
    )
    .await??;
    tracker.await??;
    timeout(Duration::from_secs(5), job.wait()).await??;
    assert_eq!(fs::read(dir.path().join("target/data"))?, b"after restart");
    assert!(client.interrupted_magnets()?.is_empty());
    Ok(())
}
