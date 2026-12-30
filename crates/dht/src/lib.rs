//! BitTorrent DHT with dual-stack routing and on-demand read-only lookups.
pub mod bencode;
mod identity;
pub mod item;
mod routing;
mod sample;
pub use sample::{DhtSample, SampleNode};
mod scrape;
pub use scrape::DhtScrape;
#[cfg(test)]
mod tests;
mod topic;
mod wire;

use anyhow::Result;
use bencode::{blob, field, int, string};
use futures::{
    StreamExt,
    stream::{BoxStream, FuturesUnordered},
};
use librqbit_core::hash_id::Id20;
use librqbit_dualstack_sockets::{BindOpts, UdpSocket};
use parking_lot::Mutex;
use routing::State;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{Semaphore, mpsc, oneshot},
    time::timeout,
};
use tokio_util::sync::CancellationToken;
pub use wire::external;
use wire::{Query, Server, endpoint, id, strings};

pub const DHT_BOOTSTRAP: &[&str] = &["dht.transmissionbt.com:6881", "dht.libtorrent.org:25401"];

#[derive(Serialize)]
pub struct Stats {
    pub id: String,
    pub outstanding_requests: usize,
    pub routing_table_size: usize,
    pub routing_table_size_v6: usize,
}

type Key = (SocketAddr, [u8; 8], Option<Id20>);
pub struct Dht {
    samples: Mutex<HashMap<SocketAddr, Option<Instant>>>,
    topics: Mutex<HashMap<Id20, std::sync::Weak<topic::Topic>>>,
    socket: UdpSocket,
    votes: Mutex<[identity::Votes; 2]>,
    state: Mutex<State>,
    read_only: bool,
    local: bool,
    bootstrap: Vec<String>,
    pending: Mutex<HashMap<Key, oneshot::Sender<Vec<u8>>>>,
    seed_walks: Semaphore,
    slots: Semaphore,
    cancel: CancellationToken,
    path: Option<PathBuf>,
    writer: tokio::sync::Mutex<()>,
}

struct Pending<'a>(&'a Dht, Key);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().remove(&self.1);
    }
}

fn distance(a: Id20, b: Id20) -> [u8; 20] {
    std::array::from_fn(|i| a.0[i] ^ b.0[i])
}

fn allowed(addr: SocketAddr, local: bool) -> bool {
    addr.port() != 0 && (external(addr.ip()) || local && addr.ip().is_loopback())
}

impl Dht {
    /// Start a node. Cancel the supplied token to stop the socket and all lookups.
    pub async fn bind(
        port: Option<u16>,
        v4: bool,
        bootstrap: Option<Vec<String>>,
        read_only: bool,
        path: Option<PathBuf>,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>> {
        let ip = if v4 {
            IpAddr::from([0; 4])
        } else {
            IpAddr::from([0; 16])
        };
        Self::bind_on(ip, port, bootstrap, read_only, path, cancel).await
    }

    /// Bind one independent BEP 45 node. Use a separate checkpoint path per local IP.
    pub async fn bind_on(
        ip: IpAddr,
        port: Option<u16>,
        bootstrap: Option<Vec<String>>,
        read_only: bool,
        path: Option<PathBuf>,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>> {
        let bootstrap =
            bootstrap.unwrap_or_else(|| DHT_BOOTSTRAP.iter().map(|s| s.to_string()).collect());
        let local = !bootstrap.is_empty()
            && bootstrap
                .iter()
                .all(|s| s.parse::<SocketAddr>().is_ok_and(|a| a.ip().is_loopback()));
        let path = path.filter(|_| !read_only);
        let saved = if let Some(p) = &path {
            tokio::fs::read(p)
                .await
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .and_then(|v| State::restore(v, local))
        } else {
            None
        };
        let (mut state, stored) =
            saved.unwrap_or_else(|| (State::new(Id20::new(rand::random())), 0));
        if external(ip) {
            state.table(SocketAddr::new(ip, 0)).rebind(ip);
        }
        let bind = |port| {
            UdpSocket::bind_udp(
                SocketAddr::new(ip, port),
                BindOpts {
                    request_dualstack: ip.is_ipv6() && ip.is_unspecified(),
                    ..Default::default()
                },
            )
        };
        let socket = match bind(port.unwrap_or(stored)) {
            Err(_) if port.is_none() && stored != 0 => bind(0)?,
            result => result?,
        };
        let d = Arc::new(Self {
            samples: Mutex::default(),
            topics: Mutex::default(),
            socket,
            votes: Mutex::default(),
            state: Mutex::new(state),
            read_only,
            local,
            bootstrap,
            pending: Mutex::default(),
            seed_walks: Semaphore::new(4),
            slots: Semaphore::new(16),
            cancel,
            path,
            writer: Default::default(),
        });
        let node = d.clone();
        tokio::spawn(async move {
            tokio::select! {
                _=node.cancel.cancelled()=>(),
                _=node.receive()=>(),
            }
        });
        if !read_only {
            let node = d.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _=node.cancel.cancelled()=>(),
                    _=node.refresh()=>(),
                }
            });
            let node = d.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _=node.cancel.cancelled()=>break,
                        _=tokio::time::sleep(Duration::from_secs(60))=>(),
                    }
                    node.state.lock().expire();
                    node.save().await;
                }
            });
        }
        Ok(d)
    }

    fn node_id(&self, addr: SocketAddr) -> Id20 {
        self.state.lock().table(addr).id
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }
    /// Recent external IPv4 and IPv6 addresses confirmed by independent networks.
    pub fn external_addresses(&self) -> [Option<IpAddr>; 2] {
        let votes = self.votes.lock();
        [votes[0].confirmed(), votes[1].confirmed()]
    }
    pub fn listen_addr(&self) -> SocketAddr {
        self.socket.bind_addr()
    }
    /// Whether this socket can send to the remote address family.
    pub fn supports(&self, addr: SocketAddr) -> bool {
        self.socket.is_dualstack() || addr.is_ipv4() == self.listen_addr().is_ipv4()
    }

    fn home_id(&self) -> Id20 {
        let addr = self.listen_addr();
        self.state.lock().tables[usize::from(addr.is_ipv6() && !self.socket.is_dualstack())].id
    }

    pub fn stats(&self) -> Stats {
        let id = self.home_id().as_string();
        let state = self.state.lock();
        Stats {
            id,
            outstanding_requests: self.pending.lock().len(),
            routing_table_size: state.tables[0].size,
            routing_table_size_v6: state.tables[1].size,
        }
    }

    /// Checkpoint discovery data independently of torrent resume data.
    pub async fn save(&self) {
        let Some(p) = &self.path else { return };
        let _guard = self.writer.lock().await;
        let snapshot = self.state.lock().clone().snapshot(self.listen_addr());
        let tmp = p.with_extension("json.tmp");
        let result = async {
            tokio::fs::write(&tmp, serde_json::to_vec(&snapshot)?).await?;
            tokio::fs::rename(tmp, p).await
        }
        .await;
        if let Err(e) = result {
            tracing::warn!("saving DHT state: {e}")
        }
    }

    async fn receive(&self) {
        let mut buf = [0; 4097];
        let mut server = Server::default();
        let mut checks = FuturesUnordered::new();
        loop {
            let (n, from) = tokio::select! {
                _=checks.next(),if !checks.is_empty()=>continue,
                result=self.socket.recv_from(&mut buf)=>match result{
                    Ok(pair)=>pair,
                    Err(_)=>{tokio::time::sleep(Duration::from_millis(10)).await;continue}
                }
            };
            if n == buf.len() {
                continue;
            }
            let msg = &buf[..n];
            let Some(channel) = topic::channel(msg) else {
                continue;
            };
            match blob(msg, b"y") {
                Some(b"r" | b"e") if field(msg, b"q").is_none() => {
                    if let Some(tid) = blob(msg, b"t").and_then(|b| b.try_into().ok())
                        && let Some(tx) = self.pending.lock().remove(&(from, tid, channel))
                    {
                        let _ = tx.send(msg.to_vec());
                    }
                }
                Some(b"q") if !self.read_only => {
                    if let Some(reply) = server.reply(self, from, msg) {
                        let _ = self.socket.send_to(&reply, from).await;
                        if channel.is_none()
                            && checks.len() < 2
                            && int(msg, b"ro") != Some(1)
                            && !self.state.lock().table(from).known(from)
                        {
                            checks.push(self.query(from, Query::Ping));
                        }
                    }
                }
                _ => (),
            }
        }
    }

    async fn query(&self, addr: SocketAddr, q: Query<'_>) -> Option<(Id20, Vec<u8>)> {
        self.request(addr, q, true).await
    }

    async fn request(
        &self,
        addr: SocketAddr,
        q: Query<'_>,
        learn: bool,
    ) -> Option<(Id20, Vec<u8>)> {
        let reply = self.transact(addr, q).await?;
        let r = field(&reply, b"r")?;
        let remote = id(r, b"id")?;
        if remote == self.node_id(addr) {
            return None;
        }
        let router = !learn
            && [b"nodes".as_slice(), b"nodes6"]
                .iter()
                .any(|k| blob(r, k).is_some_and(|v| !v.is_empty()));
        if !router && !self.read_only && int(&reply, b"ro") != Some(1) && allowed(addr, self.local)
        {
            self.state
                .lock()
                .table(addr)
                .insert(remote, addr, Some(Instant::now()));
        }
        Some((remote, r.to_vec()))
    }

    async fn transact(&self, addr: SocketAddr, q: Query<'_>) -> Option<Vec<u8>> {
        self.scoped(addr, q, None).await
    }

    async fn scoped(
        &self,
        addr: SocketAddr,
        q: Query<'_>,
        channel: Option<Id20>,
    ) -> Option<Vec<u8>> {
        if !self.supports(addr) {
            return None;
        }
        let _slot = self.slots.acquire().await.ok()?;
        let tid = rand::random::<[u8; 8]>();
        let msg = q.packet(self, addr, &tid, channel);
        let (tx, rx) = oneshot::channel();
        let _pending = Pending(self, (addr, tid, channel));
        self.pending.lock().insert((addr, tid, channel), tx);
        self.socket.send_to(&msg, addr).await.ok()?;
        let Ok(Ok(reply)) = timeout(Duration::from_secs(2), rx).await else {
            if channel.is_none() {
                self.state.lock().table(addr).failed(addr);
            }
            return None;
        };
        if channel.is_none()
            && let Some(observed) = blob(&reply, b"ip").and_then(|raw| endpoint(raw, false))
            && self.votes.lock()[usize::from(addr.is_ipv6())].record(addr.ip(), observed.ip())
        {
            self.state.lock().table(addr).rebind(observed.ip());
        }
        Some(reply)
    }

    async fn refresh(&self) {
        let mut target = self.home_id();
        loop {
            self.walk(target, None, None, false, None, None).await;
            let stats = self.stats();
            let wait = if stats.routing_table_size + stats.routing_table_size_v6 == 0 {
                30
            } else {
                600
            };
            tokio::time::sleep(Duration::from_secs(wait)).await;
            target = Id20::new(rand::random());
        }
    }

    /// On-demand DHT scrape. Absence of usable filters is distinct from an empty swarm.
    pub async fn scrape(&self, hash: Id20) -> Option<DhtScrape> {
        let mut filters = scrape::Filters::default();
        tokio::select! {
            _=self.cancel.cancelled()=>None,
            _=self.walk(hash,None,None,false,Some(&mut filters),None)=>filters.finish(),
        }
    }

    /// Stream discovered endpoints until the receiver is dropped or the node stops.
    pub fn get_peers(
        self: &Arc<Self>,
        hash: Id20,
        announce: Option<u16>,
    ) -> BoxStream<'static, SocketAddr> {
        self.get_peers_with_seed(hash, announce, || false)
    }

    /// Re-evaluate completeness on each announce round.
    pub fn get_peers_with_seed(
        self: &Arc<Self>,
        hash: Id20,
        announce: Option<u16>,
        is_seed: impl Fn() -> bool + Send + Sync + 'static,
    ) -> BoxStream<'static, SocketAddr> {
        let (tx, mut rx) = mpsc::channel(64);
        let d = self.clone();
        tokio::spawn(async move {
            tokio::select! {
                _=d.cancel.cancelled()=>(),
                _=tx.closed()=>(),
                _=async{
                    loop{
                        let seed=is_seed();
                        let permit=if seed {Some(d.seed_walks.acquire().await.unwrap())} else {None};
                        d.walk(hash,Some(&tx),announce.filter(|p|*p!=0 && !d.read_only),seed,None,None).await;
                        drop(permit);
                        tokio::time::sleep(Duration::from_secs(300)).await;
                    }
                }=>(),
            }
        });
        futures::stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed()
    }

    async fn walk(
        &self,
        target: Id20,
        tx: Option<&mpsc::Sender<SocketAddr>>,
        announce: Option<u16>,
        seed: bool,
        mut filters: Option<&mut scrape::Filters>,
        mut items: Option<&mut item::Lookup<'_>>,
    ) {
        let scrape = filters.is_some();
        let values = items.is_some();
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        let mut peers = HashSet::new();
        let mut tokens = Vec::new();
        for table in &self.state.lock().tables {
            for (id, addr) in table.closest(target, false) {
                if self.supports(addr) {
                    candidates.push((distance(id, target), addr))
                }
            }
        }
        let mut bootstrapped = false;
        let mut roots = HashSet::new();
        let mut closest = Vec::new();
        let mut requests = FuturesUnordered::new();
        loop {
            candidates.sort_unstable_by(|a, b| b.cmp(a));
            while requests.len() < 4 && seen.len() < 32 {
                let Some((dist, addr)) = candidates.pop() else {
                    break;
                };
                if closest.len() == 8 && dist >= closest[7] {
                    break;
                }
                if seen.insert(addr) {
                    let learn = !roots.contains(&addr);
                    requests.push(async move {
                        let q = if values {
                            Query::Read(target, None)
                        } else if tx.is_some() || scrape {
                            Query::Get(target, seed, scrape)
                        } else {
                            Query::Find(target)
                        };
                        (addr, self.request(addr, q, learn).await)
                    });
                }
            }
            let Some((from, reply)) = requests.next().await else {
                // A reply from a sparse startup table can arrive before bootstrap finishes.
                if !bootstrapped
                    && seen.len() < 32
                    && closest.len() < 8
                    && peers.is_empty()
                    && (!scrape || closest.is_empty())
                {
                    bootstrapped = true;
                    let hosts = self
                        .bootstrap
                        .iter()
                        .map(|host| timeout(Duration::from_secs(3), tokio::net::lookup_host(host)));
                    for addrs in futures::future::join_all(hosts).await {
                        if let Ok(Ok(addrs)) = addrs {
                            for addr in addrs.filter(|a| self.supports(*a)).take(4) {
                                roots.insert(addr);
                                candidates.push(([0; 20], addr));
                            }
                        }
                    }

                    continue;
                }
                break;
            };
            let Some((remote, r)) = reply else { continue };
            if let Some(f) = filters.as_deref_mut() {
                f.merge(&r)
            }
            if let Some(lookup) = items.as_deref_mut() {
                lookup.accept(target, from, &r)
            }
            let compliant = identity::valid(remote, from.ip());
            if compliant {
                let token = blob(&r, b"token").filter(|v| !v.is_empty() && v.len() <= 128);
                let dist = distance(remote, target);
                if (announce.is_none() && !values) || token.is_some() {
                    closest.push(dist);
                    closest.sort_unstable();
                    closest.truncate(8);
                }
                if (announce.is_some() || values)
                    && let Some(token) = token
                {
                    tokens.push((dist, from, token.to_vec()));
                }
            }
            if let Some(tx) = tx {
                for raw in strings(&r, b"values") {
                    if let Some(addr) = endpoint(raw, self.local && from.ip().is_loopback())
                        && self.supports(addr)
                        && peers.len() < 64
                        && peers.insert(addr)
                    {
                        let _ = tx.try_send(addr);
                    }
                }
                if peers.len() == 64 && announce.is_none() {
                    break;
                }
            }
            for (key, width) in [(b"nodes".as_slice(), 26), (b"nodes6".as_slice(), 38)] {
                for node in blob(&r, key)
                    .unwrap_or_default()
                    .chunks_exact(width)
                    .take(8)
                {
                    let node_id = Id20::new(node[..20].try_into().unwrap());
                    if let Some(addr) = endpoint(&node[20..], self.local && from.ip().is_loopback())
                        && node_id != self.node_id(addr)
                        && self.supports(addr)
                        && !seen.contains(&addr)
                    {
                        candidates.push((distance(node_id, target), addr))
                    }
                }
            }
        }
        drop(requests);
        if let Some(lookup) = items {
            lookup.tokens = tokens;
            return;
        }
        if let Some(port) = announce {
            tokens.sort_unstable();
            futures::stream::iter(tokens.into_iter().take(8))
                .for_each_concurrent(4, |(_, addr, token)| async move {
                    self.query(addr, Query::Announce(target, port, &token, seed))
                        .await;
                })
                .await;
        }
    }
}
