use std::{fs, path::PathBuf, time::Duration};
use tokio::time::timeout;
use ztorrent_rust::{AddOptions, Client, ClientBuilder, Error, Version};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("zt-test-{:032x}", rand::random::<u128>()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn client(&self, name: &str) -> ClientBuilder {
        Client::builder()
            .download_dir(self.0.join(name))
            .listen(([127, 0, 0, 1], 0).into())
            .dht(false)
            .trackers(false)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cross_session_transfer() -> Result<(), Error> {
    let dir = Sandbox::new();
    let source = dir.client("source").build().await?;
    let target = dir.client("target").build().await?;
    let data: Vec<u8> = (0..524305).map(|i| (i % 251) as u8).collect();
    for version in [Version::V1, Version::V2, Version::Hybrid] {
        let name = format!("{version:?}.bin");
        fs::write(dir.0.join("source").join(&name), &data)?;
        let seed = source.seed_with(&name, version, vec![]).await?;
        let copy = target
            .add_with(
                seed.metainfo()?.as_slice(),
                AddOptions {
                    paused: true,
                    peers: vec![source.local_addr()],
                    ..Default::default()
                },
            )
            .await?;
        assert!(copy.status()?.paused);
        assert_eq!(copy.files()?[0].length, data.len());
        assert!(copy.select_files([1]).await.is_err());
        copy.select_pieces(0..=0, None).await?;
        copy.select_files([0]).await?;
        copy.resume().await?;
        timeout(Duration::from_secs(10), copy.wait()).await??;
        assert!(copy.status()?.finished);
        assert_eq!(copy.status()?.progress_bytes, data.len());
        assert_eq!(copy.read(0, 262140, 16).await?, &data[262140..262156]);
        assert_eq!(fs::read(dir.0.join("target").join(name))?, data);
        copy.pause().await?;
        copy.remove().await?;
        assert!(copy.status().is_err());
    }
    assert!(target.torrents().is_empty());
    target.close().await;
    source.close().await;
    Ok(())
}

#[tokio::test]
async fn magnet_and_shutdown() -> Result<(), Error> {
    let dir = Sandbox::new();
    let source = dir.client("source").build().await?;
    fs::write(dir.0.join("source/example"), [7; 16385])?;
    let seed = source.seed("example").await?;
    let target = dir.client("magnet").build().await?;
    let magnet = seed.magnet()?;
    let copy = timeout(
        Duration::from_secs(10),
        target.add_with(
            magnet.as_str(),
            AddOptions {
                peers: vec![source.local_addr()],
                ..Default::default()
            },
        ),
    )
    .await??;
    timeout(Duration::from_secs(10), copy.wait()).await??;
    assert_eq!(copy.read(0, 16384, 100).await?, [7]);
    target.close().await;
    assert!(copy.status().is_err());

    let idle = dir.client("idle").build().await?;
    let job = idle.add(seed.metainfo()?.as_slice()).await?;
    let mut wait = std::pin::pin!(job.wait());
    assert!(timeout(Duration::from_millis(20), &mut wait).await.is_err());
    drop(idle);
    assert!(timeout(Duration::from_secs(1), wait).await?.is_err());
    Ok(())
}

#[tokio::test]
async fn reject_unsafe_roots_and_invalid_input() -> Result<(), Error> {
    let dir = Sandbox::new();
    assert!(Client::builder().build().await.is_err());
    assert!(
        dir.client("root")
            .state_dir(dir.0.join("root/state"))
            .build()
            .await
            .is_err()
    );
    let client = dir.client("client").build().await?;
    assert!(client.add("not a magnet").await.is_err());
    assert!(client.add(b"invalid".as_slice()).await.is_err());
    fs::write(dir.0.join("outside"), b"outside")?;
    assert!(client.seed("../outside").await.is_err());
    Ok(())
}

#[tokio::test]
async fn reject_legacy_state_before_writing_files() -> Result<(), Error> {
    let dir = Sandbox::new();
    let state = dir.0.join("state");
    fs::create_dir(&state)?;
    let legacy = state.join("session.json");
    fs::write(&legacy, b"{}")?;
    let result = dir.client("files").state_dir(&state).build().await;
    let Err(error) = result else {
        panic!("opened a legacy session");
    };
    assert!(error.to_string().contains("session.json"));
    assert_eq!(fs::read(legacy)?, b"{}");
    assert_eq!(fs::read_dir(state)?.count(), 1);
    Ok(())
}

#[tokio::test]
async fn restore_seed() -> Result<(), Error> {
    let dir = Sandbox::new();
    let open = || dir.client("root").state_dir(dir.0.join("state")).build();
    let client = open().await?;
    fs::write(dir.0.join("root/sample"), b"verified")?;
    let seed = client.seed("sample").await?;
    let magnet = seed.magnet()?;
    client.close().await;
    let restored = open().await?;
    let jobs = restored.torrents();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].magnet()?, magnet);
    assert_eq!(jobs[0].read(0, 0, 8).await?, b"verified");
    restored.close().await;
    Ok(())
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn sqlite_checkpoint_survives_interrupted_session() -> Result<(), Error> {
    let dir = Sandbox::new();
    let state = dir.0.join("state");
    let open = || dir.client("source").state_dir(&state).build_sqlite();
    let source = open().await?;
    let target = dir.client("target").build().await?;
    let path = dir.0.join("source/example");
    fs::write(&path, [7; 16385])?;
    let seed = source.seed("example").await?;
    let copy = target.add(seed.metainfo()?.as_slice()).await?;
    copy.add_peer(source.local_addr()).await?;
    timeout(Duration::from_secs(8), copy.wait()).await??;
    target.close().await;
    let sent = seed.status()?.uploaded_bytes;
    assert!(sent >= 16385);
    let db = rusqlite::Connection::open(state.join("session.db"))?;
    timeout(Duration::from_secs(25), async {
        loop {
            let count: i64 = db
                .query_row(
                    "SELECT count(*) FROM jobs JOIN snapshots USING(hash) WHERE sent >= 16385",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            if count == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await?;
    assert!(source.statistics().1.len() >= 15);
    drop(source);
    let source = open().await?;
    assert_eq!(source.statistics().0, [0, sent]);
    assert!(source.torrents()[0].status()?.finished);
    drop(source);
    db.execute("UPDATE snapshots SET data=x'00'", [])?;
    fs::write(path, [8; 16385])?;
    let source = open().await?;
    assert!(!source.torrents()[0].status()?.finished);
    source.torrents()[0].remove().await?;
    assert_eq!(source.statistics().0, [0, sent]);
    source.close().await;
    let source = open().await?;
    assert!(source.torrents().is_empty());
    assert_eq!(source.statistics().0, [0, sent]);
    source.close().await;
    Ok(())
}

#[cfg(feature = "sqlite")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_options_write_preserves_live_and_restored_state() -> Result<(), Error> {
    let dir = Sandbox::new();
    let source = dir.client("source").build().await?;
    fs::write(dir.0.join("source/example"), [7; 16385])?;
    let meta = source.seed("example").await?.metainfo()?;
    fs::write(dir.0.join("source/second"), [8; 16385])?;
    let second = source.seed("second").await?.metainfo()?;
    source.close().await;

    for slots in [0, 1] {
        let state = dir.0.join(format!("state-{slots}"));
        let open = || {
            dir.client(&format!("target-{slots}"))
                .state_dir(&state)
                .download_slots(slots)
                .build_sqlite()
        };
        let client = open().await?;
        let job = client.add(meta.as_slice()).await?;
        let other = client.add(second.as_slice()).await?;
        assert_eq!(other.status()?.queued, slots == 1);
        let db = rusqlite::Connection::open(state.join("session.db"))?;
        let fail = || {
            db.execute_batch(
                "CREATE TRIGGER reject_options BEFORE UPDATE OF options ON jobs
                 BEGIN SELECT RAISE(FAIL, 'options rejected'); END;",
            )
        };
        let allow = || db.execute_batch("DROP TRIGGER reject_options;");
        fail()?;
        assert!(job.pause().await.is_err());
        assert!(!job.status()?.paused);
        assert_eq!(other.status()?.queued, slots == 1);
        assert!(other.pause().await.is_err());
        assert_eq!(other.status()?.queued, slots == 1);
        assert!(job.select_files([]).await.is_err());
        assert!(!job.status()?.finished);
        assert!(job.select_pieces(0..=0, None).await.is_err());
        assert!(!job.status()?.finished);
        allow()?;
        job.pause().await?;
        assert!(!other.status()?.queued);
        fail()?;
        assert!(job.resume().await.is_err());
        assert!(job.status()?.paused);
        assert!(!other.status()?.queued);
        allow()?;
        other.remove().await?;
        client.close().await;

        let client = open().await?;
        let job = client.torrents().pop().unwrap();
        assert!(job.status()?.paused);
        assert!(!job.status()?.finished);
        job.resume().await?;
        job.select_files([]).await?;
        client.close().await;

        let client = open().await?;
        let status = client.torrents()[0].status()?;
        assert!(!status.paused && status.finished);
        client.close().await;
    }
    Ok(())
}

#[test]
fn pending_scan_allows_controls_and_protects_output() -> Result<(), Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()?
        .block_on(async {
            let dir = Sandbox::new();
            let source = dir.client("source").build().await?;
            let target = dir.client("target").build().await?;
            fs::write(dir.0.join("target/live"), b"live")?;
            let live = target.seed("live").await?;
            let path = dir.0.join("source/data");
            fs::write(&path, b"first")?;
            let seed = source.seed("data").await?;
            let meta = seed.metainfo()?;
            seed.remove().await?;
            fs::write(path, b"other")?;
            let other = source.seed("data").await?.metainfo()?;
            fs::write(dir.0.join("target/data"), b"first")?;
            let options = AddOptions {
                overwrite: true,
                paused: true,
                ..Default::default()
            };
            let add = |raw| target.add_with(raw, options.clone());

            // Occupy the only blocking worker to suspend the scan deterministically.
            let (release, wait) = tokio::sync::oneshot::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || wait.blocking_recv());
            let mut first = Box::pin(add(meta.as_slice()));
            assert!(futures::poll!(&mut first).is_pending());
            let start = std::time::Instant::now();
            let controls = timeout(Duration::from_millis(500), async {
                live.pause().await?;
                live.remove_with_files().await
            })
            .await;
            eprintln!("pause and remove: {:?}", start.elapsed());
            controls??;
            assert!(target.torrents().is_empty());
            drop(first);
            // Without the worker's reservation a non-overwriting add would
            // immediately fail on the existing output file.
            let mut probe = Box::pin(target.add(other.as_slice()));
            assert!(futures::poll!(&mut probe).is_pending());
            drop(probe);
            let mut retry = Box::pin(add(meta.as_slice()));
            assert!(futures::poll!(&mut retry).is_pending());
            release.send(()).unwrap();
            blocker.await??;
            let (registered, duplicate, conflict) =
                tokio::join!(retry, add(meta.as_slice()), add(other.as_slice()));
            let registered = registered?;
            assert!(registered.status()?.finished);
            assert_eq!(registered.session_id(), duplicate?.session_id());
            assert!(conflict.is_err());
            assert_eq!(target.torrents().len(), 1);
            target.close().await;
            source.close().await;
            Ok(())
        })
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn shared_shutdown_retries_failed_checkpoint_and_closes_all_handles() -> Result<(), Error> {
    use std::sync::Arc;

    let dir = Sandbox::new();
    let state = dir.0.join("state");
    let open = || dir.client("source").state_dir(&state).build_sqlite();
    let client = Arc::new(open().await?);
    let retained = client.clone();
    fs::write(dir.0.join("source/example"), b"verified")?;
    let seed = client.seed("example").await?;
    let meta = seed.metainfo()?;
    let db = rusqlite::Connection::open(state.join("session.db"))?;
    db.execute_batch(
        "CREATE TRIGGER reject_snapshot BEFORE INSERT ON snapshots
        BEGIN SELECT RAISE(FAIL, 'test checkpoint failure'); END;",
    )?;
    let error = client.shutdown().await.unwrap_err();
    assert!(format!("{error:#}").contains("test checkpoint failure"));
    assert!(seed.resume().await.is_err());
    assert!(retained.add(meta.as_slice()).await.is_err());
    assert!(retained.set_download_slots(1).await.is_err());

    db.execute_batch("DROP TRIGGER reject_snapshot")?;
    let before = retained.statistics().1.len();
    tokio::try_join!(client.shutdown(), retained.shutdown())?;
    client.shutdown().await?;
    assert_eq!(retained.statistics().1.len(), before + 1);
    let count: usize = db.query_row("SELECT count(*) FROM snapshots", [], |row| row.get(0))?;
    assert_eq!(count, 1);
    drop(client);
    let restored = open().await?;
    assert!(restored.torrents()[0].status()?.finished);
    assert!(retained.seed("example").await.is_err());
    restored.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn seek_interrupts_a_large_background_piece() -> Result<(), Error> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    let dir = Sandbox::new();
    let client = dir.client("seek").build().await?;
    let mut meta =
        b"d4:infod6:lengthi16777216e4:name5:movie12:piece lengthi4194304e6:pieces80:".to_vec();
    use sha1::{Digest, Sha1};
    meta.extend(Sha1::digest(vec![0; 4 << 20]).repeat(4));
    meta.extend(b"ee");
    let copy = client.add(meta.as_slice()).await?;
    let mut socket = TcpStream::connect(client.local_addr()).await?;
    let mut hello = b"\x13BitTorrent protocol".to_vec();
    hello.extend([0; 8]);
    let hash = copy.info_hash()?;
    for i in (0..40).step_by(2) {
        hello.push(u8::from_str_radix(&hash[i..i + 2], 16)?);
    }
    hello.extend([7; 20]);
    hello.extend([0, 0, 0, 2, 5, 0xf0, 0, 0, 0, 1, 1]);
    socket.write_all(&hello).await?;
    timeout(Duration::from_secs(5), socket.read_exact(&mut [0; 68])).await??;
    async fn request(peer: &mut TcpStream) -> Result<Vec<u8>, Error> {
        loop {
            let size = peer.read_u32().await? as usize;
            assert!(size <= 1024);
            let mut msg = vec![0; size];
            peer.read_exact(&mut msg).await?;
            if msg.first() == Some(&6) {
                return Ok(msg);
            }
        }
    }
    let mut requests = Vec::new();
    for _ in 0..16 {
        requests.push(timeout(Duration::from_secs(3), request(&mut socket)).await??);
    }
    let old = u32::from_be_bytes(requests[0][1..5].try_into()?);
    let target = (old + 2) % 4;
    let mut playback = copy.playback(0)?;
    let mut read = std::pin::pin!(playback.read(u64::from(target) << 22, 1, 1_000_000));
    assert!(timeout(Duration::from_millis(20), &mut read).await.is_err());
    // Release half a window. The peer still owes most of the original 4 MiB.
    for req in &requests[..8] {
        socket.write_u32(9 + 16384).await?;
        socket.write_u8(7).await?;
        socket.write_all(&req[1..9]).await?;
        socket.write_all(&[0; 16384]).await?;
    }
    assert_eq!(copy.status()?.progress_bytes, 0);
    timeout(Duration::from_secs(5), async {
        for _ in 0..256 {
            let req = request(&mut socket).await?;
            assert_eq!(&req[1..5], &target.to_be_bytes());
            socket.write_u32(9 + 16384).await?;
            socket.write_u8(7).await?;
            socket.write_all(&req[1..9]).await?;
            socket.write_all(&[0; 16384]).await?;
        }
        let resumed = request(&mut socket).await?;
        assert_eq!(&resumed[1..5], &old.to_be_bytes());
        assert_eq!(&resumed[5..9], &(16_u32 * 16384).to_be_bytes());
        assert_eq!(read.await?, vec![0]);
        Ok::<_, Error>(())
    })
    .await??;
    client.close().await;
    Ok(())
}

#[tokio::test]
async fn metadata_retries_a_peer_that_drops_the_first_connection() -> Result<(), Error> {
    use tokio::net::{TcpListener, TcpStream};
    let dir = Sandbox::new();
    let source = dir.client("source").build().await?;
    fs::write(dir.0.join("source/example"), b"recovered")?;
    let seed = source.seed("example").await?;
    let target = dir.client("target").build().await?;
    let proxy = TcpListener::bind("127.0.0.1:0").await?;
    let addr = proxy.local_addr()?;
    let magnet = seed.magnet()?;
    let forward = async {
        drop(proxy.accept().await?);
        let (mut client, _) = proxy.accept().await?;
        let mut upstream = TcpStream::connect(source.local_addr()).await?;
        tokio::io::copy_bidirectional(&mut client, &mut upstream).await
    };
    let add = target.add_with(
        magnet.as_str(),
        AddOptions {
            paused: true,
            peers: vec![addr],
            ..Default::default()
        },
    );
    let (result, _) = timeout(Duration::from_secs(6), async { tokio::join!(add, forward) }).await?;
    assert_eq!(result?.files()?[0].length, 9);
    Ok(())
}

#[cfg(feature = "webrtc")]
#[tokio::test]
async fn idle_ip_peer_does_not_suppress_webtorrent() -> Result<(), Error> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let dir = Sandbox::new();
    let source = dir.client("source").build().await?;
    let ws = TcpListener::bind("127.0.0.1:0").await?;
    let ip = TcpListener::bind("127.0.0.1:0").await?;
    fs::write(dir.0.join("source/example"), [1; 16385])?;
    let seed = source
        .seed_with(
            "example",
            Version::V1,
            vec![
                format!("ws://{}", ws.local_addr()?),
                "http://127.0.0.1:1/announce".into(),
            ],
        )
        .await?;
    let target = dir
        .client("target")
        .trackers(true)
        .webrtc(vec![])
        .build()
        .await?;
    let job = target
        .add_with(
            seed.metainfo()?.as_slice(),
            AddOptions {
                peers: vec![ip.local_addr()?],
                ..Default::default()
            },
        )
        .await?;
    timeout(Duration::from_secs(10), async {
        let (mut peer, _) = ip.accept().await?;
        let mut hello = [0; 68];
        peer.read_exact(&mut hello).await?;
        hello[48..].fill(42);
        peer.write_all(&hello).await?;
        assert!(timeout(Duration::from_secs(2), ws.accept()).await.is_err());
        assert_eq!(job.status()?.peers, 1);
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::{accept_async, tungstenite::Message};
        use ztorrent_rust::{TrackerFailure, TrackerState};

        let mut tracker = accept_async(ws.accept().await?.0).await?;
        let announce = tracker.next().await.unwrap()?;
        let request: serde_json::Value = serde_json::from_slice(&announce.into_data())?;
        let response = serde_json::json!({"action":"announce", "info_hash":request["info_hash"], "interval":60});
        tracker.send(Message::text(response.to_string())).await?;
        while job.activity()?.trackers[0] != TrackerState::Success {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(job.activity()?.transports[0].active, 1);
        tracker.send(Message::text(r#"{"failure reason":"rejected"}"#)).await?;
        while job.activity()?.trackers[0] != TrackerState::Failed(TrackerFailure::Rejected) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(job.status()?.peers, 1);
        Ok::<_, Error>(())
    })
    .await??;
    Ok(())
}

#[tokio::test]
async fn read_only_seed_survives_restart_and_verifies_changed_links() -> Result<(), Error> {
    let dir = Sandbox::new();
    let open = || dir.client("root").state_dir(dir.0.join("state")).build();
    let owner = dir
        .client("root")
        .read_only_seeds()
        .state_dir(dir.0.join("state"))
        .build()
        .await?;
    let original = dir.0.join("original");
    fs::write(&original, b"verified")?;
    fs::hard_link(&original, dir.0.join("root/sample"))?;
    let seed = owner.seed("sample").await?;
    let raw = seed.metainfo()?;
    let (checkpoint, _, _) = seed.seed_checkpoint()?;
    owner.shutdown().await?;
    let owner = open().await?;
    let seed = &owner.torrents()[0];
    let (_, resumed, checked) = seed.seed_checkpoint()?;
    assert_eq!((resumed, checked), (1, 0));
    assert!(seed.remove_with_files().await.is_err());
    seed.remove().await?;
    let verified = owner
        .resume_seed(PathBuf::new(), raw.clone(), vec![0], true)
        .await?;
    assert_eq!(verified.seed_checkpoint()?.2, 1);
    verified.remove().await?;
    fs::write(&original, b"modified")?;
    assert!(
        owner
            .resume_seed(PathBuf::new(), raw, checkpoint, false)
            .await
            .is_err()
    );
    assert!(owner.torrents().is_empty());
    assert_eq!(fs::read(original)?, b"modified");
    Ok(())
}

#[tokio::test]
async fn cached_lookup_preserves_the_peer_and_rejects_another_hash() -> Result<(), Error> {
    let dir = Sandbox::new();
    let source = dir.client("source").build().await?;
    fs::write(dir.0.join("source/example"), b"payload")?;
    let seed = source.seed("example").await?;
    let target = dir.client("target").download_only().build().await?;
    let magnet = seed.magnet()?;
    let (raw, peer) = timeout(
        Duration::from_secs(5),
        target.resolve_metainfo(&magnet, &[source.local_addr()]),
    )
    .await??;
    assert_eq!(peer, Some(source.local_addr()));
    assert!(
        Client::cached_metainfo(&magnet.replace(&seed.info_hash()?, &"0".repeat(40)), &raw)
            .is_err()
    );
    let clean = Client::cached_metainfo(&magnet, &raw)?;
    let copy = target
        .add_with(
            clean.as_slice(),
            AddOptions {
                peers: peer.into_iter().collect(),
                ..Default::default()
            },
        )
        .await?;
    timeout(Duration::from_secs(5), copy.wait()).await??;
    assert_eq!(copy.read(0, 0, 7).await?, b"payload");
    Ok(())
}

#[test]
fn independent_hash_folders_can_register_while_a_scan_is_blocked() -> Result<(), Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()?
        .block_on(async {
            let dir = Sandbox::new();
            let source = dir.client("source").build().await?;
            let target = dir.client("target").build().await?;
            fs::write(dir.0.join("source/a"), b"a")?;
            fs::write(dir.0.join("source/b"), b"b")?;
            let a = source.seed("a").await?;
            let b = source.seed("b").await?;
            let raw = a.metainfo()?;
            let (release, wait) = tokio::sync::oneshot::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || wait.blocking_recv());
            let add = |overwrite| {
                target.add_labeled(
                    raw.as_slice(),
                    AddOptions {
                        overwrite,
                        paused: true,
                        ..Default::default()
                    },
                    vec![],
                    Some(a.info_hash().unwrap()),
                )
            };
            let mut first = Box::pin(add(true));
            assert!(futures::poll!(&mut first).is_pending());
            let mut duplicate = Box::pin(add(false));
            assert!(futures::poll!(&mut duplicate).is_pending());
            timeout(
                Duration::from_secs(1),
                target.add_labeled(
                    b.metainfo()?.as_slice(),
                    AddOptions::default(),
                    vec![],
                    Some(b.info_hash()?),
                ),
            )
            .await??;
            release.send(()).unwrap();
            blocker.await??;
            assert_eq!(first.await?.session_id(), duplicate.await?.session_id());
            Ok(())
        })
}

#[tokio::test]
#[ignore = "local timing run"]
async fn seed_restart_timing() -> Result<(), Error> {
    use std::time::Instant;
    let dir = Sandbox::new();
    let source = dir.client("seed").read_only_seeds().build().await?;
    let payload = vec![42; 256 << 10];
    let mut seeds = Vec::new();
    for index in 0..1000 {
        let name = format!("{index}.bin");
        fs::write(dir.0.join("seed").join(&name), &payload)?;
        let job = source.seed(name).await?;
        seeds.push((job.metainfo()?, job.seed_checkpoint()?.0));
        job.remove().await?;
    }
    source.shutdown().await?;
    for warm in [false, true] {
        let owner = dir.client("seed").build().await?;
        let start = Instant::now();
        let mut counts = (0, 0);
        for (raw, snapshot) in &seeds {
            let job = owner
                .resume_seed(
                    PathBuf::new(),
                    raw.clone(),
                    if warm { snapshot.clone() } else { Vec::new() },
                    true,
                )
                .await?;
            let (_, restored, checked) = job.seed_checkpoint()?;
            counts.0 += restored;
            counts.1 += checked;
        }
        eprintln!(
            "1000 seeds: {:?}, restored/checked {counts:?}",
            start.elapsed()
        );
        assert_eq!(counts, if warm { (1000, 0) } else { (0, 1000) });
        owner.shutdown().await?;
    }
    Ok(())
}

#[tokio::test]
async fn public_tracker_policy_blocks_local_addresses() -> Result<(), Error> {
    let dir = Sandbox::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let client = dir
        .client("root")
        .trackers(true)
        .public_trackers_only()
        .build()
        .await?;
    assert!(
        client
            .tracker_scrape(&format!("http://127.0.0.1:{port}/announce"), &[[7; 20]])
            .await
            .is_err()
    );
    fs::write(dir.0.join("root/sample"), b"verified")?;
    client
        .seed_with(
            "sample",
            Version::V1,
            vec![
                format!("http://127.0.0.1:{port}/"),
                format!("http://localhost:{port}/"),
            ],
        )
        .await?;
    assert!(
        timeout(Duration::from_millis(500), listener.accept())
            .await
            .is_err()
    );
    client.shutdown().await
}

#[tokio::test]
async fn private_tracker_failover() -> Result<(), Error> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let dir = Sandbox::new();
    let first = TcpListener::bind("127.0.0.1:0").await?;
    let backup = TcpListener::bind("127.0.0.1:0").await?;
    let ignored = TcpListener::bind("127.0.0.1:0").await?;
    let url = |listener: &TcpListener| {
        let s = format!("http://{}/announce", listener.local_addr().unwrap());
        format!("{}:{s}", s.len())
    };
    let raw = format!(
        "d8:announce{}13:announce-listll{}el{}ee4:infod6:lengthi1e4:name1:x12:piece lengthi16384e6:pieces20:abcdefghijklmnopqrst7:privatei1eee",
        url(&ignored),
        url(&first),
        url(&backup)
    );
    let client = dir.client("root").trackers(true).build().await?;
    let job = client.add(raw.as_bytes()).await?;
    let hash = job.info_hash()?.parse::<librqbit_core::hash_id::Id20>()?;
    assert!(
        client
            .dht_scrape(hash.0)
            .await
            .unwrap_err()
            .to_string()
            .contains("private torrents")
    );
    let (mut socket, _) = timeout(Duration::from_secs(3), first.accept()).await??;
    assert!(socket.read(&mut [0; 2048]).await? > 0);
    for listener in [&backup, &ignored] {
        assert!(
            timeout(Duration::from_millis(150), listener.accept())
                .await
                .is_err()
        );
    }
    let peer = TcpListener::bind("127.0.0.1:0").await?;
    assert!(job.add_peer(peer.local_addr()?).await.is_err());
    let mut response =
        b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nd8:intervali1e5:peers6:\x7f\x00\x00\x01"
            .to_vec();
    response.extend_from_slice(&peer.local_addr()?.port().to_be_bytes());
    response.push(b'e');
    socket.write_all(&response).await?;
    drop(socket);
    let (mut old, _) = timeout(Duration::from_secs(3), peer.accept()).await??;
    let mut hello = [0; 68];
    old.read_exact(&mut hello).await?;
    hello[48..].fill(42);
    old.write_all(&hello).await?;
    let (mut socket, _) = timeout(Duration::from_secs(3), first.accept()).await??;
    assert!(socket.read(&mut [0; 2048]).await? > 0);
    socket
        .write_all(b"HTTP/1.1 503 Failed\r\nConnection: close\r\n\r\nd14:failure reason4:gone8:retry in5:nevere")
        .await?;
    drop(socket);
    let (mut next, _) = timeout(Duration::from_secs(3), backup.accept()).await??;
    assert!(next.read(&mut [0; 2048]).await? > 0);
    timeout(Duration::from_secs(2), old.read_to_end(&mut Vec::new())).await??;
    next.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nd8:intervali600e5:peers0:e")
        .await?;
    drop(next);
    timeout(Duration::from_secs(3), async {
        while job.activity().unwrap().trackers[1] != ztorrent_rust::TrackerState::Success {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    job.pause().await?;
    job.resume().await?;
    tokio::select! {
        _=first.accept()=>panic!("retried disabled tracker"),
        result=timeout(Duration::from_secs(3),backup.accept())=>{result??;}
    }
    client.shutdown().await
}

#[tokio::test]
async fn v1_padding_is_virtual_on_disk() -> Result<(), Error> {
    use sha1::{Digest, Sha1};
    let dir = Sandbox::new();
    let client = dir.client("root").build().await?;
    let root = dir.0.join("root/set");
    fs::create_dir_all(&root)?;
    fs::write(root.join("a"), b"a")?;
    fs::write(root.join("b"), b"b")?;
    let pad = "d4:attr1:p6:lengthi3e4:pathl4:.pad1:3ee";
    let mut raw = format!("d4:infod5:filesld6:lengthi1e4:pathl1:aee{pad}d6:lengthi1e4:pathl1:bee{pad}e4:name3:set12:piece lengthi4e6:pieces40:").into_bytes();
    for data in [b"a\0\0\0", b"b\0\0\0"] {
        raw.extend_from_slice(&Sha1::digest(data));
    }
    raw.extend_from_slice(b"ee");
    let job = client
        .add_with(
            raw.as_slice(),
            AddOptions {
                overwrite: true,
                ..Default::default()
            },
        )
        .await?;
    timeout(Duration::from_secs(2), job.wait()).await??;
    assert_eq!(job.files()?.len(), 2);
    assert_eq!(job.read(1, 0, 1).await?, b"b");
    assert!(!root.join(".pad").exists());
    let target = dir.client("target").build().await?;
    let copy = target
        .add_with(
            raw.as_slice(),
            AddOptions {
                peers: vec![client.local_addr()],
                ..Default::default()
            },
        )
        .await?;
    timeout(Duration::from_secs(5), copy.wait()).await??;
    assert_eq!(fs::read(dir.0.join("target/set/a"))?, b"a");
    assert_eq!(fs::read(dir.0.join("target/set/b"))?, b"b");
    assert!(!dir.0.join("target/set/.pad").exists());
    target.shutdown().await?;
    client.shutdown().await
}

#[tokio::test]
async fn super_seed_wire_waits_for_forwarding() -> Result<(), Error> {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
    };
    async fn read(socket: &mut TcpStream) -> Result<Vec<u8>, Error> {
        let len = socket.read_u32().await? as usize;
        assert!(len <= 16393);
        let mut msg = vec![0; len];
        socket.read_exact(&mut msg).await?;
        Ok(msg)
    }
    let dir = Sandbox::new();
    let client = dir.client("source").super_seed(true).build().await?;
    fs::write(dir.0.join("source/data"), vec![42; 3 * 256 * 1024])?;
    let seed = client.seed("data").await?;
    assert!(seed.status()?.super_seed);
    let mut hello = [0; 68];
    hello[..20].copy_from_slice(b"\x13BitTorrent protocol");
    hello[28..48].copy_from_slice(&hex::decode(seed.info_hash()?)?);
    timeout(Duration::from_secs(5), async {
        let mut a = TcpStream::connect(client.local_addr()).await?;
        hello[27] = 4;
        a.write_all(&hello).await?;
        a.read_exact(&mut [0; 68]).await?;
        assert_eq!(read(&mut a).await?, [15]);
        a.write_all(&[0, 0, 0, 1, 15]).await?;
        assert_eq!(read(&mut a).await?, [4, 0, 0, 0, 0]);
        let mut b = TcpStream::connect(client.local_addr()).await?;
        hello[27] = 0;
        hello[48] = 1;
        b.write_all(&hello).await?;
        b.read_exact(&mut [0; 68]).await?;
        assert_eq!(read(&mut b).await?, [5, 0]);
        // A legacy peer may omit its empty bitfield.
        assert_eq!(read(&mut b).await?, [4, 0, 0, 0, 1]);
        a.write_all(&[0, 0, 0, 1, 2]).await?;
        assert_eq!(read(&mut a).await?, [1]);
        let mut request = [0, 0, 0, 13, 6, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 64, 0];
        a.write_all(&request).await?;
        assert_eq!(read(&mut a).await?[0], 16);
        request[8] = 0;
        for offset in (0u32..256 * 1024).step_by(16384) {
            request[9..13].copy_from_slice(&offset.to_be_bytes());
            a.write_all(&request).await?;
            let reply = read(&mut a).await?;
            assert_eq!(reply[0], 7);
            assert_eq!(&reply[9..], &[42; 16384]);
        }
        let have = [0, 0, 0, 5, 4, 0, 0, 0, 0];
        a.write_all(&have).await?;
        assert!(
            timeout(Duration::from_millis(150), a.read_u8())
                .await
                .is_err()
        );
        b.write_all(&have).await?;
        assert_eq!(read(&mut a).await?, [4, 0, 0, 0, 2]);
        seed.invalidate_piece(2).await?;
        assert!(!seed.status()?.super_seed);
        assert_eq!(a.read(&mut [0; 1]).await?, 0);
        Ok::<_, Error>(())
    })
    .await??;
    client.shutdown().await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn super_seed_swarm() -> Result<(), Error> {
    let dir = Sandbox::new();
    let publisher = dir.client("publisher").super_seed(true).build().await?;
    let a = dir.client("a").build().await?;
    let b = dir.client("b").build().await?;
    let data = vec![37; 4 * 256 * 1024];
    fs::write(dir.0.join("publisher/data"), &data)?;
    let seed = publisher.seed("data").await?;
    let raw = seed.metainfo()?;
    let first = a.add(raw.as_slice()).await?;
    let second = b.add(raw.as_slice()).await?;
    first.add_peer(b.local_addr()).await?;
    first.add_peer(publisher.local_addr()).await?;
    second.add_peer(publisher.local_addr()).await?;
    timeout(Duration::from_secs(12), async {
        tokio::try_join!(first.wait(), second.wait())
    })
    .await??;
    assert!(!first.status()?.super_seed);
    assert_eq!(fs::read(dir.0.join("a/data"))?, data);
    assert_eq!(fs::read(dir.0.join("b/data"))?, data);
    assert!(seed.status()?.uploaded_bytes < (2 * data.len()) as u64);
    a.shutdown().await?;
    b.shutdown().await?;
    publisher.shutdown().await
}

#[cfg(feature = "sqlite")]
#[tokio::test]
async fn bep38_reuses_verified_data_across_restarts() -> Result<(), Error> {
    use sha1::{Digest, Sha1};
    let dir = Sandbox::new();
    let open = || {
        dir.client("root")
            .state_dir(dir.0.join("state"))
            .build_sqlite()
    };
    let root = dir.0.join("root");
    let info = |name: &str, data: &[u8], piece: usize, extra: &str| {
        let mut raw = format!(
            "d{extra}6:lengthi{}e4:name{}:{name}12:piece lengthi{piece}e6:pieces{}:",
            data.len(),
            name.len(),
            20 * data.len().div_ceil(piece)
        )
        .into_bytes();
        for part in data.chunks(piece) {
            raw.extend(Sha1::digest(part));
        }
        raw.push(b'e');
        raw
    };
    let wrap = |info: &[u8]| [b"d4:info".as_slice(), info, b"e"].concat();
    let client = open().await?;
    let later = info("renamed", b"efghxxxx", 4, "");
    let first = info("original", b"abcdefgh", 4, "11:collectionsl3:onee");
    let raw = [
        b"d11:collectionsl3:twoe4:info".as_slice(),
        &first,
        b"7:similarl20:",
        &Sha1::digest(&later),
        b"ee",
    ]
    .concat();
    fs::write(root.join("original"), b"abcdefgh")?;
    let src = client
        .add_with(
            raw.as_slice(),
            AddOptions {
                overwrite: true,
                paused: true,
                ..Default::default()
            },
        )
        .await?;
    assert!(src.status()?.finished);
    client.close().await;
    let client = open().await?;
    let paused = || AddOptions {
        paused: true,
        ..Default::default()
    };
    let mut private = info("private", b"abcdefgh", 4, "11:collectionsl3:onee");
    private.pop();
    private.extend(b"7:privatei1ee");
    let isolated = client.add_with(wrap(&private).as_slice(), paused()).await?;
    assert_eq!(isolated.status()?.reused_bytes, 0);
    let job = client.add_with(wrap(&later).as_slice(), paused()).await?;
    let status = job.status()?;
    assert_eq!(
        (
            status.reused_bytes,
            status.progress_bytes,
            status.received_bytes
        ),
        (4, 4, 0)
    );
    assert_eq!(fs::read(root.join("renamed"))?, b"efgh");
    for (name, collection, expected) in [("a", "one", 8), ("b", "two", 8), ("c", "zzz", 0)] {
        let raw = wrap(&info(
            name,
            b"abcdefgh",
            4,
            &format!("11:collectionsl3:{collection}e"),
        ));
        let t = client.add_with(raw.as_slice(), paused()).await?;
        assert_eq!(t.status()?.reused_bytes, expected);
    }
    client.close().await;
    let client = open().await?;
    let saved = client
        .torrents()
        .into_iter()
        .find(|t| t.status().unwrap().name == "renamed")
        .unwrap();
    assert_eq!(saved.status()?.reused_bytes, 4);
    client.close().await;
    Ok(())
}

#[tokio::test]
async fn bep38_rechecks_named_files_and_respects_selection() -> Result<(), Error> {
    use sha1::{Digest, Sha1};
    let dir = Sandbox::new();
    let client = dir.client("root").build().await?;
    let root = dir.0.join("root");
    fs::write(root.join("track"), b"abcdefgh")?;
    let seed = client.seed("track").await?;
    let mut raw=b"d4:infod5:filesld6:lengthi8e4:pathl5:trackeed6:lengthi4e4:pathl4:skipeee4:name3:new12:piece lengthi4e6:pieces60:".to_vec();
    for piece in [b"abcd", b"xxxx", b"abcd"] {
        raw.extend(Sha1::digest(piece));
    }
    raw.extend(b"e7:similarl20:");
    raw.extend(hex::decode(seed.info_hash()?)?);
    raw.extend(b"ee");
    let t = client
        .add_with(
            raw.as_slice(),
            AddOptions {
                paused: true,
                only_files: Some(vec![0]),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(t.status()?.reused_bytes, 4);
    assert_eq!(fs::read(root.join("new/track"))?, b"abcd");
    assert!(fs::read(root.join("new/skip"))?.is_empty());
    assert_eq!(fs::read(root.join("track"))?, b"abcdefgh");
    client.close().await;
    Ok(())
}

#[tokio::test]
async fn bep38_reuses_v2_pieces_in_hybrid_downloads() -> Result<(), Error> {
    let dir = Sandbox::new();
    let client = dir.client("root").build().await?;
    let publisher = dir.client("publisher").build().await?;
    let data = vec![42; (256 << 10) + 7];
    fs::write(dir.0.join("root/old"), &data)?;
    fs::write(dir.0.join("publisher/new"), &data)?;
    let seed = client.seed_with("old", Version::V2, vec![]).await?;
    let mut raw = publisher
        .seed_with("new", Version::Hybrid, vec![])
        .await?
        .metainfo()?;
    raw.pop();
    raw.extend(b"7:similarl20:");
    raw.extend(hex::decode(seed.info_hash()?)?);
    raw.extend(b"ee");
    let copy = client.add(raw.as_slice()).await?;
    assert_eq!(copy.status()?.reused_bytes, data.len());
    assert_eq!(fs::read(dir.0.join("root/new"))?, data);
    client.close().await;
    publisher.close().await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_candidates_do_not_block_incoming_seeds() -> Result<(), Error> {
    let dir = Sandbox::new();
    let count = std::env::var("ZT_SEED_COUNT").map_or(8, |s| s.parse::<usize>().unwrap());
    let owner = dir
        .client("library")
        .utp(false)
        .session_peer_limit((count / 2).clamp(1, 256))
        .read_only_seeds()
        .build()
        .await?;
    let dummy = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = dummy.local_addr()?;
    tokio::spawn(async move {
        while let Ok((socket, _)) = dummy.accept().await {
            drop(socket);
        }
    });
    #[cfg(unix)]
    let baseline = fs::read_dir("/dev/fd").ok().map(|files| files.count());
    let mut seeds = Vec::new();
    let started = std::time::Instant::now();
    for i in 0..count {
        let path = dir.0.join(format!("library/{i}.bin"));
        fs::write(&path, [42; 4096])?;
        let seed = owner.seed_with(path, Version::V2, vec![]).await?;
        seed.add_peer(addr).await?;
        seeds.push(seed);
    }
    eprintln!("{count} seeds registered in {:?}", started.elapsed());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(seeds.iter().all(|t| t.peer_candidates().unwrap() == 1));
    #[cfg(unix)]
    if let Ok(files) = fs::read_dir("/dev/fd") {
        let open = files.count();
        eprintln!("open descriptors {open}");
        if count >= 1000 {
            assert!(open < baseline.unwrap() + 512);
        }
    }
    let reader = dir
        .client("reader")
        .utp(false)
        .download_only()
        .build()
        .await?;
    let mut times = vec![];
    assert!(seeds.last().unwrap().transfer_policy()?.1 >= 1);
    for n in 0..count.min(50) {
        let i = count - 1 - n * count / count.min(50);
        let start = std::time::Instant::now();
        let copy = reader
            .add_with(
                seeds[i].metainfo()?.as_slice(),
                AddOptions {
                    peers: vec![owner.local_addr()],
                    ..Default::default()
                },
            )
            .await?;
        assert_eq!(
            timeout(Duration::from_secs(4), copy.read(0, 0, 4096)).await??,
            vec![42; 4096]
        );
        times.push(start.elapsed());
    }
    times.sort();
    eprintln!(
        "{} verified reads, p95 {:?}",
        times.len(),
        times[(times.len() * 95).div_ceil(100) - 1]
    );
    reader.close().await;
    owner.close().await;
    Ok(())
}

#[tokio::test]
async fn read_only_seed_refuses_replaced_file() -> Result<(), Error> {
    let dir = Sandbox::new();
    let owner = dir.client("library").read_only_seeds().build().await?;
    let path = dir.0.join("library/song");
    fs::write(&path, b"original")?;
    let seed = owner.seed("song").await?;
    fs::rename(&path, dir.0.join("original"))?;
    fs::write(&path, b"replaced")?;
    assert!(seed.read(0, 0, 8).await.is_err());
    owner.close().await;
    Ok(())
}

#[cfg(feature = "webrtc")]
#[tokio::test]
async fn passive_seeds_share_socket_and_leave_independently() -> Result<(), Error> {
    use futures::StreamExt;
    let dir = Sandbox::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("ws://{}/", listener.local_addr()?);
    let owner = dir
        .client("library")
        .trackers(true)
        .webrtc(vec![])
        .read_only_seeds()
        .build()
        .await?;
    let mut seeds = vec![];
    for name in ["one", "two"] {
        fs::write(dir.0.join("library").join(name), name)?;
        seeds.push(
            owner
                .seed_with(
                    name,
                    Version::V1,
                    vec![
                        url.clone(),
                        format!("http://{}/announce", listener.local_addr()?),
                    ],
                )
                .await?,
        );
    }
    let (stream, _) = timeout(Duration::from_secs(5), listener.accept()).await??;
    let mut ws = tokio_tungstenite::accept_async(stream).await?;
    let mut hashes = std::collections::HashSet::new();
    for event in ["started", "started", "stopped"] {
        if event == "stopped" {
            seeds[0].remove().await?;
        }
        let frame = timeout(Duration::from_secs(4), ws.next()).await?.unwrap()?;
        let msg: serde_json::Value = serde_json::from_slice(&frame.into_data())?;
        assert_eq!(msg["event"], event);
        assert!(msg["offers"].is_null());
        let hash = msg["info_hash"].as_str().unwrap().to_owned();
        if event == "started" {
            assert!(hashes.insert(hash));
        } else {
            assert!(hashes.remove(&hash));
        }
    }
    // A tracker without the session header still gets both regular announces.
    let (http, _) = timeout(Duration::from_secs(4), listener.accept()).await??;
    http.readable().await?;
    let mut buf = [0; 1024];
    let len = http.try_read(&mut buf)?;
    assert!(buf[..len].starts_with(b"GET /announce?"));
    drop(http);
    owner.close().await;
    Ok(())
}

#[cfg(feature = "webrtc")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "build apps/tracker first"]
async fn tracker_session_serves_tcp_and_webrtc() -> Result<(), Error> {
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
    };
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let bin = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/tracker/target/debug/z-torrent-tracker");
    let launch = |port: u16| -> Result<_, Error> {
        let mut server = Server(
            Command::new(&bin)
                .env("ZT_BIND", "127.0.0.1")
                .env("PORT", port.to_string())
                .stderr(Stdio::piped())
                .spawn()?,
        );
        let line = BufReader::new(server.0.stderr.take().unwrap())
            .lines()
            .next()
            .expect("tracker did not start")?;
        let addr = line
            .split_whitespace()
            .last()
            .unwrap()
            .parse::<std::net::SocketAddr>()?;
        Ok((server, addr))
    };
    let (server, addr) = launch(0)?;
    let http = reqwest::Client::builder().no_proxy().build()?;
    let dir = Sandbox::new();
    let rtc = |name: &str| {
        dir.client(name)
            .trackers(true)
            .utp(false)
            .webrtc(vec![])
            .rtc_host(std::net::Ipv4Addr::LOCALHOST)
    };
    let owner = rtc("library").read_only_seeds().build().await?;
    let mut seeds = vec![];
    let n = std::env::var("ZT_SEED_COUNT").map_or(32, |v| v.parse::<usize>().unwrap());
    assert!((2..=100_000).contains(&n));
    for i in 0..n {
        let path = dir.0.join(format!("library/{i}.bin"));
        fs::write(&path, [42; 4096])?;
        seeds.push(
            owner
                .seed_with(
                    path,
                    Version::V2,
                    vec![format!("http://{addr}/announce"), format!("ws://{addr}/")],
                )
                .await?,
        );
    }
    let stats = || async {
        let text = http
            .get(format!("http://{addr}/stats.json"))
            .send()
            .await?
            .text()
            .await?;
        Ok::<serde_json::Value, Error>(serde_json::from_str(&text)?)
    };
    let registered = || async {
        timeout(Duration::from_secs(12), async {
            loop {
                let snapshot = stats().await.unwrap();
                if snapshot["memberships"] == n && snapshot["sockets"] == 1 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
    };
    registered().await?;
    drop(server);
    let (_restarted, _) = launch(addr.port())?;
    registered().await?;
    let seed = seeds.last().unwrap();
    for (name, client, index) in [
        ("tcp", dir.client("tcp").trackers(true).utp(false), 0),
        ("rtc", rtc("rtc").tcp(false), 2),
    ] {
        let reader = client.download_only().build().await?;
        let copy = reader.add(seed.metainfo()?.as_slice()).await?;
        let result = timeout(Duration::from_secs(12), copy.read(0, 0, 4096)).await;
        assert!(result.is_ok(), "failed {name} transfer");
        assert_eq!(result??, vec![42; 4096]);
        assert_eq!(copy.activity()?.transports[index].downloaded, 4096);
        reader.close().await;
    }
    assert!(
        http.get(format!("http://{addr}/metrics"))
            .send()
            .await?
            .text()
            .await?
            .lines()
            .any(|l| l.starts_with("zt_tracker_demand_total ") && !l.ends_with(" 0"))
    );
    seeds[0].remove().await?;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(stats().await?["activeTorrents"], n - 1);
    owner.close().await;
    Ok(())
}
