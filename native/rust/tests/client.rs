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
    source.close().await;
    Ok(())
}
