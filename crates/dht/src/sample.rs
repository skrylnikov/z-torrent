//! BEP 51 sampling is independent of torrent jobs and BEP 44 storage.
use super::*;
use anyhow::{Context, ensure};
use rand::seq::IteratorRandom;

// Leave room for eight IPv4 and eight IPv6 contacts and a 64-byte transaction ID.
const LIMIT: usize = 24;
const REFRESH: usize = 300;

impl State {
    pub fn sample_interval(&self) -> usize {
        if self.peers.len() > LIMIT { REFRESH } else { 0 }
    }

    pub fn sample_bytes(&mut self) -> &[u8] {
        let interval = self.sample_interval();
        let (generated, data) = &mut self.sample;
        if generated.is_none_or(|t| t.elapsed().as_secs() >= interval as u64) {
            data.clear();
            for key in self.peers.keys().choose_multiple(&mut rand::rng(), LIMIT) {
                if let Ok(hash) = key.parse::<Id20>() {
                    data.extend(hash.0);
                }
            }
            *generated = (interval > 0).then(Instant::now);
        }
        data
    }
}

#[derive(Debug, Serialize)]
pub struct SampleNode {
    pub id: String,
    pub addr: SocketAddr,
}

/// One node's BEP 51 response. Hashes and node IDs are hexadecimal.
#[derive(Debug, Serialize)]
pub struct DhtSample {
    pub id: String,
    pub interval: usize,
    pub num: usize,
    pub samples: Vec<String>,
    pub nodes: Vec<SampleNode>,
}

impl DhtSample {
    fn parse(id: Id20, r: &[u8], local: bool) -> Result<Option<Self>> {
        let Some(mut raw) = field(r, b"samples") else {
            return Ok(None);
        };
        let bytes = string(&mut raw).context("invalid DHT samples")?;
        let interval = int(r, b"interval")
            .filter(|v| *v <= 21600)
            .context("invalid sample interval")?;
        let num = int(r, b"num").context("missing sample count")?;
        ensure!(
            bytes.len() % 20 == 0 && bytes.len() / 20 <= num,
            "invalid DHT sample length"
        );
        let samples = bytes.as_chunks::<20>().0.iter().map(hex::encode).collect();
        let mut nodes = Vec::new();
        for (key, width) in [(b"nodes".as_slice(), 26), (b"nodes6", 38)] {
            if let Some(mut raw) = field(r, key) {
                let data = string(&mut raw).context("invalid compact nodes")?;
                ensure!(data.len() % width == 0, "invalid compact node length");
                for node in data.chunks_exact(width) {
                    if let Some(addr) = endpoint(&node[20..], local) {
                        nodes.push(SampleNode {
                            id: hex::encode(&node[..20]),
                            addr,
                        });
                    }
                }
            }
        }
        Ok(Some(Self {
            id: id.as_string(),
            interval,
            num,
            samples,
            nodes,
        }))
    }
}

// Release the in-flight reservation even if the caller cancels a lookup.
struct Request<'a>(&'a Dht, SocketAddr);
impl Drop for Request<'_> {
    fn drop(&mut self) {
        let mut requests = self.0.samples.lock();
        if matches!(requests.get(&self.1), Some(None)) {
            requests.remove(&self.1);
        }
    }
}

impl Dht {
    /// Sample a verified routing contact without adding a separate crawler.
    pub async fn sample_known(&self) -> Result<Option<DhtSample>> {
        let target = rand::random();
        let addr = self
            .state
            .lock()
            .tables
            .iter()
            .flat_map(|table| table.closest(Id20::new(target), true))
            .choose(&mut rand::rng());
        match addr {
            Some((_, addr)) => self.sample_infohashes(addr, target).await,
            None => Ok(None),
        }
    }

    /// Query one endpoint. An unsupported or unresponsive node yields None.
    pub async fn sample_infohashes(
        &self,
        addr: SocketAddr,
        target: [u8; 20],
    ) -> Result<Option<DhtSample>> {
        ensure!(
            self.supports(addr)
                && addr.ip() == addr.ip().to_canonical()
                && allowed(addr, self.local),
            "invalid DHT sample endpoint"
        );
        {
            let mut requests = self.samples.lock();
            let now = Instant::now();
            requests.retain(|_, until| until.is_none_or(|t| t > now));
            ensure!(
                !requests.contains_key(&addr),
                "DHT sample pending or within refresh interval"
            );
            ensure!(requests.len() < 4096, "DHT sample request limit reached");
            requests.insert(addr, None);
        }
        let _request = Request(self, addr);
        let reply = tokio::select! {
            _=self.cancel.cancelled()=>anyhow::bail!("DHT stopped"),
            result=self.query(addr,Query::Sample(Id20::new(target)))=>result
        };
        let Some((id, r)) = reply else {
            return Ok(None);
        };
        let sample = DhtSample::parse(id, &r, self.local && addr.ip().is_loopback())?;
        if let Some(value) = &sample
            && value.interval > 0
        {
            self.samples.lock().insert(
                addr,
                Some(Instant::now() + Duration::from_secs(value.interval as u64)),
            );
        }
        Ok(sample)
    }
}

#[test]
fn rejects_partial_records_and_invalid_counts() {
    let parse = |r: &[u8]| DhtSample::parse(Id20::new([1; 20]), r, false);
    assert!(parse(b"d5:nodes0:e").unwrap().is_none());
    assert!(
        parse(b"d8:intervali21600e3:numi0e7:samples0:e")
            .unwrap()
            .unwrap()
            .samples
            .is_empty()
    );
    for r in [
        b"d8:intervali21601e3:numi0e7:samples0:e".as_slice(),
        b"d8:intervali1e3:numi0e7:samples20:12345678901234567890e",
        b"d8:intervali0e3:numi1e7:samples1:xe",
        b"d8:intervali0e5:nodes1:x3:numi0e7:samples0:e",
    ] {
        assert!(parse(r).is_err());
    }
}

#[tokio::test]
async fn bep51_sample_and_cooldown() -> Result<()> {
    let cancel = CancellationToken::new();
    let bind = |ro| {
        Dht::bind(
            None,
            false,
            Some(vec!["127.0.0.1:1".into()]),
            ro,
            None,
            cancel.clone(),
        )
    };
    let server = bind(false).await?;
    let reader = bind(true).await?;
    let port = server.listen_addr().port();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    reader
        .state
        .lock()
        .table(addr)
        .insert(Id20::new([1; 20]), addr, Some(Instant::now()));
    let empty = reader.sample_known().await?.unwrap();
    assert_eq!((empty.num, empty.samples.len()), (0, 0));
    {
        let mut state = server.state.lock();
        for n in 1..=64 {
            let hash = Id20::new([n; 20]);
            state.announce(hash, addr, false);
            if n <= 8 {
                for peer in [
                    SocketAddr::from(([127, 0, 0, 1], n as u16)),
                    SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, n as u16)),
                ] {
                    state.table(peer).insert(hash, peer, Some(Instant::now()));
                }
            }
        }
    }
    let sample = reader.sample_infohashes(addr, [1; 20]).await?.unwrap();
    assert_eq!(
        (sample.num, sample.interval, sample.samples.len()),
        (64, REFRESH, LIMIT)
    );
    assert_eq!(sample.samples.iter().collect::<HashSet<_>>().len(), LIMIT);
    assert_eq!(sample.nodes.len(), 16);
    assert!(
        sample
            .samples
            .iter()
            .all(|h| server.state.lock().peers.contains_key(h))
    );
    assert!(reader.sample_infohashes(addr, [2; 20]).await.is_err());
    let v6 = SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port));
    let next = reader.sample_infohashes(v6, [2; 20]).await?.unwrap();
    assert_eq!(sample.samples, next.samples);
    assert_ne!(sample.nodes[0].id, next.nodes[0].id);
    let query = Query::Sample(Id20::new([3; 20])).packet(&reader, v6, &[7; 64], None);
    let reply = Server::default().reply(&server, v6, &query).unwrap();
    assert!(reply.len() <= 1232);
    assert!(bencode::canonical(&reply));
    assert!(blob(field(&reply, b"r").unwrap(), b"token").is_none());
    cancel.cancel();
    Ok(())
}
