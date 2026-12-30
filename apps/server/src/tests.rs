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
async fn feed_requires_explicit_selection() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let client = Arc::new(
        Client::builder()
            .download_dir(dir.path())
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .trackers(false)
            .build()
            .await?,
    );
    let router = app(
        client.clone(),
        "test".into(),
        Arc::new(Config::new(
            &client,
            dir.path().to_owned(),
            Settings::default(),
        )),
    );
    fs::create_dir(dir.path().join("head"))?;
    fs::write(
        dir.path().join("head/numbers.torrent"),
        include_bytes!("../../../tests/fixtures/data/numbers.torrent"),
    )?;
    let feed = client
        .seed_feed(
            "head",
            ztorrent_rust::FeedOptions {
                items: vec!["numbers.torrent".into()],
                ..Default::default()
            },
            vec![],
        )
        .await?;
    let hash = feed.info_hash()?;
    let details = inspect::inspect(State(client.clone()), Path(hash.clone()))
        .await
        .unwrap();
    assert_eq!(details.0["feed_items"], json!([0]));
    assert_eq!(
        call(&router, &format!("/{hash}/feed/1"), &[])
            .await
            .status(),
        422
    );
    assert_eq!(client.torrents().len(), 1);
    assert_eq!(
        call(&router, &format!("/{hash}/feed/0"), &[])
            .await
            .status(),
        201
    );
    assert_eq!(client.torrents().len(), 2);
    client.shutdown().await?;
    Ok(())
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
    let req = Request::post("/api/catalog/view")
        .header("authorization", "Bearer test")
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), 200);
    let view: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(
        view,
        json!({"total":0,"last_hour":0,"bytes":0,"limit":0,"entries":[]})
    );
    for url in ["file:///tmp/rss", "http://127.0.0.1/feed", "http://[::1]/"] {
        assert_eq!(call(&router, "/rss", url.as_bytes()).await.status(), 422);
    }
    assert!(client.subscriptions().is_empty());
    let rss = "/api/catalog.rss";
    let req = Request::get(rss).body(Body::empty()).unwrap();
    assert_eq!(router.clone().oneshot(req).await.unwrap().status(), 401);
    for (builder, body, status) in [
        (Request::get(rss), String::new(), 200),
        (Request::post(rss), "пример".into(), 200),
        (Request::post(rss), "a".repeat(1025), 413),
    ] {
        let req = builder
            .header("authorization", "Bearer test")
            .body(Body::from(body))
            .unwrap();
        let response = router.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), status);
        if status == 200 {
            assert_eq!(
                response.headers()["content-type"],
                "application/rss+xml; charset=utf-8"
            );
            assert_eq!(response.headers()["cache-control"], "no-store");
            let body =
                String::from_utf8(to_bytes(response.into_body(), 1024).await.unwrap().to_vec())
                    .unwrap();
            assert!(body.ends_with("</channel></rss>"));
            assert!(!body.contains("<item>"));
        }
    }
    assert!(!dir.path().join("state/catalog.db").exists());
    for (token, length, status) in [("wrong", 1, 401), ("test", 1025, 413), ("test", 10, 200)] {
        let req = Request::post("/api/catalog")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from("a".repeat(length)))
            .unwrap();
        let response = router.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), status);
        if status == 200 {
            assert_eq!(to_bytes(response.into_body(), 1024).await.unwrap(), "[]");
        }
    }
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
    let file = include_bytes!("../../../tests/fixtures/data/numbers.torrent");
    assert_eq!(call(&router, "/file", file).await.status(), 201);
    let id = rows(&router).await[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        call(&router, &format!("/{id}/follow"), &[]).await.status(),
        409
    );
    assert_eq!(
        call(&router, &format!("/{id}/pause"), &[]).await.status(),
        204
    );
    let job = client.torrents().pop().unwrap();
    let status = job.status().unwrap();
    let expected = json!({
        "known": job.peer_candidates().unwrap(),
        "id": job.info_hash().unwrap(),
        "name": status.name, "size": status.total_bytes,
        "done": status.progress_bytes, "down": status.download_bps, "up": status.upload_bps,
        "peers": status.peers, "seeds": status.seeds, "uploaded": status.uploaded_bytes,
        "lifetime": status.lifetime, "paused": true, "queued": status.queued,
        "finished": status.finished, "error": status.error
    });
    let body = call(&router, "", &[]).await.into_body();
    let response: Value = serde_json::from_slice(&to_bytes(body, 65536).await.unwrap()).unwrap();
    assert_eq!(response["rows"], json!([expected]));
    assert_eq!(response["sidebar"], json!([]));
    assert_eq!(response["statistics"][0], json!(client.statistics().0));
    assert!(response["statistics"][1].is_array());
    assert_eq!(response["nodes"], json!(client.dht_nodes()));
    assert_eq!(response["port"], client.local_addr().port());
    fs::create_dir_all(downloads.join("numbers")).unwrap();
    for entry in fs::read_dir("../../tests/fixtures/data/numbers").unwrap() {
        let entry = entry.unwrap();
        fs::copy(
            entry.path(),
            downloads.join("numbers").join(entry.file_name()),
        )
        .unwrap();
    }
    client.shutdown().await.unwrap();
    drop(router);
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
        include_bytes!("../../../tests/fixtures/data/numbers/1.txt")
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

#[tokio::test]
async fn media_requests_do_not_wait_for_extension_manager() -> anyhow::Result<()> {
    use axum::body::HttpBody;
    use extensions::manager::{media, panel};
    use tokio::time::timeout;

    let root = tempfile::tempdir()?;
    let client = Arc::new(
        Client::builder()
            .download_dir(root.path().join("downloads"))
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .trackers(false)
            .build()
            .await?,
    );
    let data = b"sample".repeat(16000);
    fs::write(root.path().join("downloads/sample.opus"), &data)?;
    let seed = client
        .seed_with_piece_length("sample.opus", ztorrent_rust::Version::V2, vec![], 32 << 10)
        .await?;
    timeout(Duration::from_secs(5), seed.wait()).await??;
    let config = Arc::new(Config::new(
        &client,
        root.path().to_owned(),
        Settings::default(),
    ));
    let (files, _) = media::catalog(&client, 0, media::Kind::All);
    let panel = panel::Panel {
        title: "Audio".into(),
        rows: vec![panel::Row {
            label: "Track".into(),
            value: "Sample".into(),
            progress: None,
            media: Some(0),
        }],
    };
    let router = app(client, "test".into(), config.clone());
    let mut manager = config.extensions.lock().await;
    let tracks = manager.player.issue("test", &panel, &files)?;
    let url = &tracks[0].url;
    let get = |path: &str| {
        let request = Request::get(path)
            .header("range", "bytes=1-3")
            .body(Body::empty())
            .unwrap();
        timeout(Duration::from_secs(2), router.clone().oneshot(request))
    };
    let response = get(url).await??;
    assert_eq!(response.status(), 206);
    assert_eq!(to_bytes(response.into_body(), 3).await?.as_ref(), b"amp");
    let request = Request::get(url)
        .header("range", "bytes=1-")
        .body(Body::empty())?;
    let response = router.clone().oneshot(request).await?;
    assert_eq!(response.status(), 206);
    assert_eq!(response.headers()["content-type"], "audio/ogg");
    let mut body = response.into_body();
    let first = std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx))
        .await
        .unwrap()?
        .into_data()
        .unwrap();
    assert_eq!(first, &data[1..32768]);
    assert_eq!(to_bytes(body, data.len()).await?, &data[32768..]);
    assert_eq!(get(&format!("{url}/cover")).await??.status(), 404);
    manager.shutdown().await;
    assert_eq!(get(url).await??.status(), 404);
    Ok(())
}
