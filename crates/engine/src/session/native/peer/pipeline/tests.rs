use super::*;

#[test]
fn only_verified_runs_are_published_across_gaps_and_files() {
    use storage::BenchWriter::*;
    for mode in [
        Ordinary,
        Prehash,
        Adaptive(Mutex::default()),
        Locked(Mutex::new(())),
        Threaded(writer::Queue::new().unwrap()),
        Grouped,
        Vectored,
    ] {
        check_verified_run(mode);
    }
}

const DATA: &[u8] = b"abcdefghijklmnopqrstuv";

fn test_torrent(mode: storage::BenchWriter) -> Arc<Torrent> {
    let data = DATA;
    let root = std::env::temp_dir();
    let layout = Layout {
        hints: Default::default(),
        feed: None,
        hash: Id20::new([0; 20]),
        name: "test".into(),
        private: true,
        trackers: Vec::new(),
        tiers: Vec::new(),
        padding: Vec::new(),
        web_seeds: Vec::new(),
        files: [(0, 13), (13, 0), (13, 9)]
            .into_iter()
            .map(|(offset, length)| storage::Entry {
                attributes: Default::default(),
                path: format!("zt-writev-{}", rand::random::<u64>()).into(),
                length,
                offset,
            })
            .collect(),
        base: root.clone(),
        folder: root.clone(),
        piece: 4,
        size: data.len(),
        v2: None,
        hashes: data.chunks(4).map(|p| Sha1::digest(p).into()).collect(),
        info: Vec::new(),
    };
    let mut store = Store::open(&root, layout, false).unwrap();
    for entry in &store.layout.files {
        std::fs::remove_file(root.join(&entry.path)).unwrap();
    }
    store.writer = mode;
    Arc::new(
        Torrent::new(
            0,
            vec![],
            store,
            vec![],
            None,
            Strategy::Sequential,
            CancellationToken::new(),
        )
        .unwrap(),
    )
}

fn piece(t: &Arc<Torrent>, i: usize) -> Piece {
    let data = DATA;
    let mut lease = t
        .reserve_from(
            &mut t.progress.lock(),
            network::Endpoint::Web(0),
            None,
            |index| index == i,
            &mut None,
        )
        .unwrap();
    assert_eq!(lease.i, i);
    let mut buf = lease.buffer.take().unwrap();
    buf.copy_from_slice(&data[4 * i..(4 * i + 4).min(data.len())]);
    Piece { lease, data: buf }
}

#[test]
fn adaptive_requires_a_full_contiguous_job_on_a_large_torrent() {
    let t = test_torrent(storage::BenchWriter::Adaptive(Mutex::default()));
    let mut batch = [piece(&t, 0), piece(&t, 1)];
    for p in &mut batch {
        p.data = t.memory.acquire(CHECK_BATCH_BYTES / 2).unwrap();
    }
    let size = prehash::MIN_SIZE;
    assert!(!Piece::eligible(&batch, size - 1));
    assert!(Piece::eligible(&batch, size));
    batch.swap(0, 1);
    assert!(!Piece::eligible(&batch, size));
    batch.swap(0, 1);
    batch[1].data = t.memory.acquire(CHECK_BATCH_BYTES / 2 - 1).unwrap();
    assert!(!Piece::eligible(&batch, size));
    batch[0].data = t.memory.acquire(CHECK_BATCH_BYTES).unwrap();
    assert!(!Piece::eligible(&batch[..1], size));
}

#[test]
fn queued_writes_cannot_publish_after_removal() {
    let t = test_torrent(storage::BenchWriter::Threaded(
        writer::Queue::new().unwrap(),
    ));
    let drain = t.writes.write();
    let batch = vec![piece(&t, 0), piece(&t, 1)];
    let pending = std::thread::spawn(move || Piece::verify_batch(batch));
    t.removed.cancel();
    drop(drain);
    let err = pending.join().unwrap().unwrap_err();
    assert_eq!(err.to_string(), "torrent removed");
    assert_eq!(t.progress.lock().bytes, 0);
    assert!(t.store.read(0, &mut [0]).is_err());
    assert_eq!(Arc::strong_count(&t), 1);
}

fn check_verified_run(mode: storage::BenchWriter) {
    let t = test_torrent(mode);
    let piece = |i| piece(&t, i);
    let mut bad = piece(2);
    bad.data[0] ^= 1;
    assert!(Piece::verify_batch(vec![piece(0), piece(1), bad, piece(3)]).is_err());
    assert_eq!(t.progress.lock().bytes, 8);
    let mut one = [0];
    assert!(t.store.read(8, &mut one).is_err());

    Piece::verify_batch(vec![piece(5), piece(2), piece(3), piece(4)]).unwrap();
    assert!(t.progress.lock().finished());
    let mut out = [0; 22];
    t.store.read(0, &mut out).unwrap();
    assert_eq!(&out, DATA);
}

#[test]
fn have_skips_complete_fast_peers_but_still_wakes_them_at_completion() {
    let t = test_torrent(storage::BenchWriter::Ordinary);
    let mut have = t.have.subscribe();
    let count = t.store.layout.count();
    let seed = || {
        Arc::new(Traffic {
            fast: true,
            pieces: count.into(),
            ..Default::default()
        })
    };
    let remote = seed();
    {
        let mut p = t.progress.lock();
        p.peers.insert(network::Endpoint::Web(0), seed());
        p.peers.insert(network::Endpoint::Web(1), remote.clone());
    }
    piece(&t, 0).verify().unwrap();
    assert!(have.is_empty());

    remote.pieces.store(count - 1, Relaxed);
    piece(&t, 1).verify().unwrap();
    assert_eq!(have.try_recv().unwrap(), 1);
    assert!(t.progress.lock().verified[1]);

    remote.pieces.store(count, Relaxed);
    let mut corrupt = piece(&t, 2);
    corrupt.data[0] ^= 1;
    assert!(corrupt.verify().is_err());
    assert!(have.is_empty());
    let addr = network::Endpoint::Web(1);
    let legacy = Traffic::default();
    legacy.pieces.store(count, Relaxed);
    t.progress.lock().peers.insert(addr, Arc::new(legacy));
    piece(&t, 2).verify().unwrap();
    assert_eq!(have.try_recv().unwrap(), 2);

    t.progress.lock().peers.insert(addr, remote);
    for i in 3..count {
        piece(&t, i).verify().unwrap();
    }
    assert_eq!(have.try_recv().unwrap(), count - 1);
    assert!(have.is_empty());
    assert!(t.progress.lock().finished());
}

#[test]
fn small_torrent_retains_every_have_for_a_slow_peer() {
    let t = test_torrent(storage::BenchWriter::Ordinary);
    let mut have = t.have.subscribe();
    for id in 0..2 {
        t.progress
            .lock()
            .peers
            .insert(network::Endpoint::Web(id), Arc::new(Traffic::default()));
    }
    let count = t.store.layout.count();
    for i in 0..count {
        piece(&t, i).verify().unwrap();
    }
    for i in 0..count {
        assert_eq!(have.try_recv().unwrap(), i);
    }
    assert!(have.is_empty());
}
