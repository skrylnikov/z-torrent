use super::*;
#[tokio::test]
async fn read_only_queries_do_not_answer_or_announce() -> Result<()> {
    let router = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let cancel = CancellationToken::new();
    let dht = Dht::bind(
        None,
        true,
        Some(vec![router.local_addr()?.to_string()]),
        true,
        None,
        cancel.clone(),
    )
    .await?;
    let mut peers = dht.get_peers(Id20::new([2; 20]), Some(6881));
    let mut buf = [0; 1024];
    let (n, from) = timeout(Duration::from_secs(2), router.recv_from(&mut buf)).await??;
    let request = &buf[..n];
    assert_eq!(int(request, b"ro"), Some(1));
    assert_eq!(blob(request, b"q"), Some(b"get_peers".as_slice()));
    assert_eq!(
        blob(field(request, b"a").unwrap(), b"info_hash"),
        Some([2; 20].as_slice())
    );
    let mut reply =
        b"d1:rd2:id20:123456789012345678905:token1:x6:valuesl6:\x08\x08\x08\x08\x1a\xe1ee1:t8:"
            .to_vec();
    reply.extend_from_slice(blob(request, b"t").unwrap());
    reply.extend_from_slice(b"1:y1:re");
    router.send_to(&reply, from).await?;
    assert_eq!(
        timeout(Duration::from_secs(2), peers.next()).await?,
        Some("8.8.8.8:6881".parse()?)
    );
    router
        .send_to(
            b"d1:ad2:id20:12345678901234567890e1:q4:ping1:t2:ab1:y1:qe",
            from,
        )
        .await?;
    assert!(
        timeout(Duration::from_millis(150), router.recv_from(&mut buf))
            .await
            .is_err()
    );
    cancel.cancel();
    Ok(())
}

#[test]
fn split_and_restore_contacts_and_peers() {
    let me = Id20::new([0; 20]);
    let mut state = State::new(me);
    let addr: SocketAddr = "127.0.0.1:7777".parse().unwrap();
    for i in 1..=16 {
        let mut bytes = [0; 20];
        bytes[0] = i * 15;
        let node = SocketAddr::new(addr.ip(), i as u16);
        state
            .table(node)
            .insert(Id20::new(bytes), node, Some(Instant::now()));
    }
    let v6 = "[::1]:7778".parse().unwrap();
    state
        .table(v6)
        .insert(Id20::new([42; 20]), v6, Some(Instant::now()));
    state.announce(me, addr, false);
    let mut value = state.snapshot(addr);
    assert_eq!(value["table"]["size"], 16);
    value["table"]["buckets"]["data"][0]["data"]["LeftRight"][0] = 9999.into();
    let (state, port) = State::restore(value, true).unwrap();
    assert_eq!(port, 7777);
    assert_eq!(state.tables[0].size, 16);
    assert_eq!(state.tables[1].size, 1);
    assert_eq!(state.tables[0].closest(me, false)[0].1.port(), 1);
    assert!(state.tables[0].closest(me, true).is_empty());
    assert_eq!(state.peers[&me.as_string()][0].addr, addr);
}

#[tokio::test]
async fn bep45_tokens_are_local_to_the_issuing_socket() -> Result<()> {
    let cancel = CancellationToken::new();
    let bind = || {
        Dht::bind_on(
            [127, 0, 0, 1].into(),
            None,
            Some(vec!["127.0.0.1:1".into()]),
            false,
            None,
            cancel.clone(),
        )
    };
    let first = bind().await?;
    let second = bind().await?;
    let client = bind().await?;
    let hash = Id20::new([6; 20]);
    let (id, reply) = client
        .query(first.listen_addr(), Query::Get(hash, false, false))
        .await
        .unwrap();
    assert_eq!(id.as_string(), first.stats().id);
    let token = blob(&reply, b"token").unwrap();
    let announce = || Query::Announce(hash, 6881, token, false);
    assert!(
        client
            .query(second.listen_addr(), announce())
            .await
            .is_none()
    );
    assert!(second.state.lock().peers.is_empty());
    assert!(
        client
            .query(first.listen_addr(), announce())
            .await
            .is_some()
    );
    cancel.cancel();
    Ok(())
}

#[tokio::test]
async fn announce_lookup_and_token_scope() -> Result<()> {
    for v4 in [true, false] {
        let cancel = CancellationToken::new();
        let host = if v4 { "127.0.0.1:1" } else { "[::1]:1" };
        let router = Dht::bind(
            None,
            v4,
            Some(vec![host.to_string()]),
            false,
            None,
            cancel.clone(),
        )
        .await?;
        let addr = SocketAddr::new(
            host.parse::<SocketAddr>()?.ip(),
            router.listen_addr().port(),
        );
        let client = Dht::bind(
            None,
            v4,
            Some(vec![addr.to_string()]),
            false,
            None,
            cancel.clone(),
        )
        .await?;
        let hash = Id20::new([9; 20]);
        let (_, reply) = client
            .query(addr, Query::Get(hash, false, false))
            .await
            .unwrap();
        let token = blob(&reply, b"token").unwrap();
        assert!(
            client
                .query(
                    addr,
                    Query::Announce(Id20::new([7; 20]), 5555, token, false)
                )
                .await
                .is_none()
        );
        assert!(router.state.lock().peers.is_empty());
        client
            .query(addr, Query::Announce(hash, 5555, token, true))
            .await
            .unwrap();
        let ro = Dht::bind(
            None,
            v4,
            Some(vec![addr.to_string()]),
            true,
            None,
            cancel.clone(),
        )
        .await?;
        let stats = ro.scrape(hash).await.unwrap();
        assert_eq!((stats.seeds, stats.peers, stats.responses), (1, 0, 1));
        client
            .query(addr, Query::Announce(hash, 5555, token, false))
            .await
            .unwrap();
        let stats = ro.scrape(hash).await.unwrap();
        assert_eq!((stats.seeds, stats.peers), (0, 1));
        let mut stream = ro.get_peers(hash, Some(3333));
        assert_eq!(
            timeout(Duration::from_secs(2), stream.next()).await?,
            Some(SocketAddr::new(addr.ip(), 5555))
        );
        assert_eq!(router.state.lock().peers[&hash.as_string()].len(), 1);
        let ro_id = ro.node_id(addr);
        assert!(
            router
                .state
                .lock()
                .table(addr)
                .closest(ro_id, false)
                .iter()
                .all(|n| n.0 != ro_id)
        );
        cancel.cancel();
    }
    Ok(())
}

#[test]
fn bep42_prefix_and_address_consensus() {
    for (ip, r, prefix) in [
        ("124.31.75.21", 1, [0x5f, 0xbf, 0xbf]),
        ("21.75.31.124", 86, [0x5a, 0x3c, 0xe9]),
        ("65.23.51.170", 22, [0xa5, 0xd4, 0x32]),
        ("84.124.73.14", 65, [0x1b, 0x03, 0x21]),
        ("43.213.53.83", 90, [0xe5, 0x6f, 0x6c]),
    ] {
        let ip = ip.parse().unwrap();
        let mut id = Id20::new([r; 20]);
        id.0[..3].copy_from_slice(&prefix);
        assert!(identity::valid(id, ip));
        id.0[2] ^= 8;
        assert!(!identity::valid(id, ip));
    }
    let mut votes = identity::Votes::default();
    let ip = "8.8.8.8".parse().unwrap();
    for host in ["1.1.1.1", "1.1.1.2", "2.2.2.2"] {
        assert!(!votes.record(host.parse().unwrap(), ip));
    }
    assert_eq!(votes.confirmed(), None);
    assert!(votes.record("3.3.3.3".parse().unwrap(), ip));
    assert_eq!(votes.confirmed(), Some(ip));
    let v6 = "2606:4700:4700::1111".parse().unwrap();
    let node = identity::bind(Id20::new([4; 20]), v6);
    assert!(identity::valid(node, v6));
    assert!(identity::valid(node, "2606:4700:4700::2".parse().unwrap()));
}

#[tokio::test]
async fn scrape_union_and_noseed_preference() -> Result<()> {
    let cancel = CancellationToken::new();
    let node = Dht::bind(
        None,
        true,
        Some(vec!["127.0.0.1:1".into()]),
        false,
        None,
        cancel.clone(),
    )
    .await?;
    let hash = Id20::new([2; 20]);
    let from = "127.0.0.1:9911".parse()?;
    let mut server = Server::default();
    let mut filters = scrape::Filters::default();
    for port in [9000, 9001] {
        {
            let mut state = node.state.lock();
            state.announce(
                hash,
                SocketAddr::new(IpAddr::from([5, 6, 7, 8]), port),
                true,
            );
            state.announce(hash, "1.2.3.4:6881".parse()?, false);
        }
        let mut req = Query::Get(hash, true, true).packet(&node, from, b"aa", None);
        req[12..32].fill(42);
        let reply = server.reply(&node, from, &req).unwrap();
        assert_eq!(endpoint(blob(&reply, b"ip").unwrap(), true), Some(from));
        let r = field(&reply, b"r").unwrap();
        assert!(r.starts_with(b"d4:BFpe256:"));
        let peers: Vec<_> = strings(r, b"values")
            .filter_map(|s| endpoint(s, false))
            .collect();
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].port(), 6881);
        assert_eq!(peers[1].port(), port);
        filters.merge(r);
    }
    filters.merge(b"d4:BFpe1:x4:BFsd1:ye");
    let stats = filters.finish().unwrap();
    assert_eq!((stats.seeds, stats.peers, stats.responses), (1, 1, 2));
    cancel.cancel();
    Ok(())
}

#[tokio::test]
async fn empty_reply_from_warm_contact_falls_back_to_bootstrap() -> Result<()> {
    let cancel = CancellationToken::new();
    let bind = |host: String| Dht::bind(None, true, Some(vec![host]), false, None, cancel.clone());
    let router = bind("127.0.0.1:1".into()).await?;
    let empty = bind("127.0.0.1:1".into()).await?;
    let local = |d: &Dht| SocketAddr::from(([127, 0, 0, 1], d.listen_addr().port()));
    let hash = Id20::new([1; 20]);
    let seed = "127.0.0.1:6891".parse()?;
    router.state.lock().announce(hash, seed, true);
    let client = Dht::bind(
        None,
        true,
        Some(vec![local(&router).to_string()]),
        true,
        None,
        cancel.clone(),
    )
    .await?;
    let addr = local(&empty);
    client
        .state
        .lock()
        .table(addr)
        .insert(empty.node_id(addr), addr, Some(Instant::now()));
    let mut peers = client.get_peers(hash, None);
    assert_eq!(
        timeout(Duration::from_secs(2), peers.next()).await?,
        Some(seed)
    );
    cancel.cancel();
    Ok(())
}

#[test]
fn bep44_reference_vectors_and_rejections() -> Result<()> {
    use item::{Item, Signature};
    let value = b"12:Hello World!".to_vec();
    assert_eq!(
        hex::encode(Item::immutable(value.clone())?.target()),
        "e5f96f6f38320f0f33959cb4d3d656452117aadb"
    );
    let key = hex::decode("77ff84905a91936367c01360803104f92432fcd904a43511876df5cdf3e7e548")?
        .try_into()
        .unwrap();
    for (salt, target, sig) in [
        (
            "",
            "4a533d47ec9c7d95b1ad75f576cffc641853b750",
            concat!(
                "305ac8aeb6c9c151fa120f120ea2cfb923564e11552d06a5d856091e5e853cff",
                "1260d3f39e4999684aa92eb73ffd136e6f4f3ecbfda0ce53a1608ecd7ae21f01"
            ),
        ),
        (
            "foobar",
            "411eba73b6f087ca51a3795d9c8c938d365e32c1",
            concat!(
                "6834284b6b24c3204eb2fea824d82f88883a3d95e8b4a21b8c0ded553d17d17d",
                "df9a8a7104b1258f30bed3787e6cb896fca78c58f8e03b5f18f14951a87d9a08"
            ),
        ),
    ] {
        let mut auth = Signature {
            key,
            salt: salt.as_bytes().to_vec(),
            seq: 1,
            sig: hex::decode(sig)?.try_into().unwrap(),
        };
        let item = Item::signed(value.clone(), auth.clone())?;
        assert_eq!(hex::encode(item.target()), target);
        auth.sig[0] ^= 1;
        assert!(Item::signed(value.clone(), auth).is_err());
    }
    for invalid in [
        b"1:x1:y".as_slice(),
        b"d1:bi1e1:ai2ee",
        b"ld1:ai1e1:ai2eee",
        b"i-0e",
    ] {
        assert!(Item::immutable(invalid.to_vec()).is_err());
    }
    assert!(item::signing_bytes(&value, &[0; 65], 1).is_err());
    Ok(())
}

#[tokio::test]
async fn bep44_roundtrip_cas_and_read_only() -> Result<()> {
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
    use item::{Item, Signature};
    let cancel = CancellationToken::new();
    let bind = |addr: String, ro| Dht::bind(None, true, Some(vec![addr]), ro, None, cancel.clone());
    let router = bind("127.0.0.1:1".into(), false).await?;
    let host = format!("127.0.0.1:{}", router.listen_addr().port());
    let writer = bind(host.clone(), false).await?;
    let reader = bind(host, true).await?;
    let value = Item::immutable(b"li1e3:abce".to_vec())?;
    assert_eq!(writer.put_item(&value, None).await?, 1);
    assert_eq!(
        reader.get_item(value.target(), &[]).await?,
        Some(value.clone())
    );
    assert!(reader.put_item(&value, None).await.is_err());
    let key = Ed25519KeyPair::generate().unwrap();
    let signed = |seq: u64| {
        let v = format!("i{seq}e").into_bytes();
        let sig = key.sign(&item::signing_bytes(&v, b"test", seq).unwrap());
        Item::signed(
            v,
            Signature {
                key: key.public_key().as_ref().try_into().unwrap(),
                seq,
                salt: b"test".to_vec(),
                sig: sig.as_ref().try_into().unwrap(),
            },
        )
        .unwrap()
    };
    let first = signed(1);
    let next = signed(2);
    writer.put_item(&first, None).await?;
    assert!(reader.subscribe_topic(first.clone()).is_err());
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let subscriber = bind(format!("127.0.0.1:{}", router.listen_addr().port()), false).await?;
    let mut updates = subscriber.subscribe_topic(first.clone())?;
    let publishing = writer.subscribe_topic(first.clone())?;
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if writer
                .topics
                .lock()
                .get(&Id20::new(first.target()))
                .and_then(|w| w.upgrade())
                .is_some_and(|t| t.has_contacts())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await?;
    writer.subscribe_topic(next.clone())?;
    tokio::time::timeout(Duration::from_secs(6), updates.changed()).await??;
    assert_eq!(*updates.borrow(), next);
    assert_eq!(*publishing.borrow(), next);
    assert_eq!(
        reader.get_item(first.target(), b"test").await?,
        Some(first.clone())
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(
        writer
            .put_item(&next, Some(0))
            .await
            .unwrap_err()
            .to_string()
            .contains("301")
    );
    writer.put_item(&next, Some(1)).await?;
    writer.refresh_item(&next).await?;
    assert!(writer.refresh_item(&first).await.is_err());
    assert!(
        writer
            .put_item(&first, None)
            .await
            .unwrap_err()
            .to_string()
            .contains("302")
    );
    assert_eq!(reader.get_item(first.target(), b"test").await?, Some(next));
    assert!(reader.get_item(first.target(), b"fake").await?.is_none());
    cancel.cancel();
    Ok(())
}
