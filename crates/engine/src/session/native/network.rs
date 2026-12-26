mod rotation;

use super::*;
use announce::{TorrentStatsProvider, TrackerComms, TrackerCommsStats, TrackerCommsStatsState};
use futures::FutureExt;
use futures::stream::{self, BoxStream, FuturesUnordered};
use librqbit_utp::{UtpSocketUdp, UtpStream};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use url::Url;

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub(super) enum Endpoint {
    Ip(SocketAddr),
    Rtc(Id20),
    Web(usize),
}
impl std::fmt::Display for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ip(addr) => write!(f, "{addr}"),
            Self::Web(index) => write!(f, "webseed:{index}"),
            Self::Rtc(id) => write!(f, "webrtc:{}", id.as_string()),
        }
    }
}

pub(super) trait Socket: AsyncRead + AsyncWrite + Send + Unpin {
    fn transport(&self) -> &'static str;
}
impl Socket for TcpStream {
    fn transport(&self) -> &'static str {
        "tcp"
    }
}
impl Socket for UtpStream {
    fn transport(&self) -> &'static str {
        "utp"
    }
}
#[derive(Clone, Default)]
pub(super) struct Addresses {
    pub manual: Vec<SocketAddr>,
    pub blocked: HashSet<SocketAddr>,
}

pub(super) enum Listener {
    Tcp(TcpListener),
    Utp(Arc<UtpSocketUdp>),
}

impl Listener {
    async fn accept(&self) -> Result<(Box<dyn Socket>, SocketAddr)> {
        match self {
            Self::Tcp(listener) => {
                let (s, addr) = listener.accept().await?;
                s.set_nodelay(true)?;
                Ok((Box::new(s), addr))
            }
            Self::Utp(listener) => {
                let s = listener.accept().await?;
                let addr = s.remote_addr();
                Ok((Box::new(s), addr))
            }
        }
    }
}

struct Lookup;

impl TorrentStatsProvider for Lookup {
    fn get(&self) -> TrackerCommsStats {
        TrackerCommsStats {
            total_bytes: 1,
            torrent_state: TrackerCommsStatsState::Live,
            ..Default::default()
        }
    }
}

impl Native {
    pub(super) async fn dial(&self, addr: SocketAddr, hash: Id20) -> Result<mse::Stream> {
        if self.tcp {
            let wait = Duration::from_secs(if self.utp.is_some() { 2 } else { 7 });
            if let Ok(Ok(stream)) = timeout(wait, TcpStream::connect(addr)).await {
                stream.set_nodelay(true)?;
                if self.encryption == Encryption::Off {
                    return Ok(mse::Stream::plain(Box::new(stream)));
                }
                match timeout(
                    Duration::from_secs(4),
                    mse::Stream::initiate(Box::new(stream), hash),
                )
                .await
                {
                    Ok(Ok(stream)) => return Ok(stream),
                    _ if self.encryption == Encryption::Required => {
                        bail!("TCP encryption required")
                    }
                    _ => {
                        let plain = timeout(wait, TcpStream::connect(addr)).await??;
                        plain.set_nodelay(true)?;
                        return Ok(mse::Stream::plain(Box::new(plain)));
                    }
                }
            }
        }
        let utp = self.utp.as_ref().context("TCP connection failed")?;
        Ok(mse::Stream::plain(Box::new(utp.connect(addr).await?)))
    }

    fn sources(
        &self,
        hash: Id20,
        urls: &[String],
        torrent: Option<Arc<Torrent>>,
    ) -> BoxStream<'static, SocketAddr> {
        let mut sources = stream::SelectAll::<BoxStream<'static, SocketAddr>>::new();
        let private = torrent.as_ref().is_some_and(|t| t.store.layout.private);
        if !private && let Some(dht) = &self.dht {
            sources.push(
                dht.get_peers(hash, torrent.as_ref().map(|_| self.announce))
                    .boxed(),
            );
        }
        if !private && let Some(lsd) = &self.lsd {
            sources.push(
                lsd.announce(hash, torrent.as_ref().map(|_| self.announce))
                    .boxed(),
            );
        }
        if let Some((http, udp)) = &self.trackers {
            let stats: Box<dyn TorrentStatsProvider> = match torrent {
                Some(t) => Box::new(torrent::TrackerStats(t)),
                None => Box::new(Lookup),
            };
            let trackers = urls
                .iter()
                .take(64)
                .filter_map(|s| Url::parse(s).ok())
                .filter(|url| matches!(url.scheme(), "http" | "https" | "udp"))
                .collect();
            if let Some(s) = TrackerComms::start(
                hash,
                self.id,
                trackers,
                stats,
                None,
                self.announce,
                http.clone(),
                udp.clone(),
            ) {
                sources.push(s);
            }
        }
        sources.boxed()
    }

    fn discover(
        &self,
        hashes: &[Id20],
        peers: &[SocketAddr],
        trackers: &[String],
        torrent: Option<Arc<Torrent>>,
    ) -> BoxStream<'static, (SocketAddr, Id20)> {
        let mut streams = stream::SelectAll::new();
        for &hash in hashes {
            let hints = stream::iter(peers.to_vec());
            streams.push(
                hints
                    .chain(self.sources(hash, trackers, torrent.clone()))
                    .map(move |addr| (addr, hash)),
            );
        }
        streams.boxed()
    }

    pub(super) fn eligible(&self, addr: SocketAddr) -> bool {
        (self.tcp || self.utp.is_some())
            && addr.port() != 0
            && !addr.ip().is_unspecified()
            && !addr.ip().is_multicast()
            && (!self.v4 || addr.is_ipv4())
            && addr != self.listen
            && !(self.listen.ip().is_unspecified()
                && addr.ip().is_loopback()
                && addr.port() == self.listen.port())
    }

    pub(super) async fn resolve(
        &self,
        uri: &str,
        peers: &[SocketAddr],
    ) -> Result<(Vec<u8>, Option<SocketAddr>, Option<Vec<usize>>)> {
        ensure!(uri.starts_with("magnet:?"), "expected magnet URI");
        let magnet = Magnet::parse(uri)?;
        let hashes: Vec<_> = magnet
            .as_id20()
            .into_iter()
            .chain(magnet.as_id32().map(v2::swarm))
            .collect();
        let mut source = self.discover(&hashes, peers, &magnet.trackers, None);
        let magnet = &magnet;
        let mut attempts = FuturesUnordered::new();
        let mut seen = HashSet::new();
        let mut rtc = signaling::Peers::new(self, &hashes, &magnet.trackers, None);
        let mut rtc_open = true;
        let mut ended = false;
        while !ended || rtc_open || !attempts.is_empty() {
            tokio::select! {
                next=source.next(), if !ended && attempts.len()<8=>{
                    let Some((addr,hash))=next else{ended=true;continue};
                    if !self.eligible(addr)||!seen.insert(addr){continue;}
                    ensure!(seen.len()<=1024,"metadata peer limit exceeded");
                    attempts.push(async move{
                        let bytes=timeout(Duration::from_secs(20),self.lookup_metadata(addr,hash,magnet)).await;
                        (Some(addr),bytes)
                    }.boxed());
                }
                next=rtc.recv(), if rtc_open && attempts.len()<8=>{
                    let Some((remote,hash,pc))=next else{rtc_open=false;continue};
                    let id=rtc.id;
                    attempts.push(async move{
                        let bytes=timeout(Duration::from_secs(20),peer::metadata_on(mse::Stream::plain(pc),hash,id,Some(remote),magnet)).await;
                        (None,bytes)
                    }.boxed());
                }
                Some((addr,result))=attempts.next(), if !attempts.is_empty()=>{
                    if let Ok(Ok(raw))=result && Layout::parse(&raw,&self.root).is_ok(){
                        return Ok((webseed::from_magnet(raw,uri)?,addr,magnet.get_select_only()));
                    }
                }
            }
        }
        bail!("no peer supplied valid metadata")
    }

    async fn lookup_metadata(
        &self,
        addr: SocketAddr,
        hash: Id20,
        magnet: &Magnet,
    ) -> Result<Vec<u8>> {
        let fetch = |swarm| async move {
            let socket = self.dial(addr, swarm).await?;
            peer::metadata_on(socket, swarm, self.id, None, magnet).await
        };
        // A hybrid seed can reject simultaneous handshakes with our same peer ID.
        // Ask the v2 swarm for the piece layers first and keep v1 as a fallback.
        if let (Some(v1), Some(v2)) = (magnet.as_id20(), magnet.as_id32()) {
            if let Ok(Ok(raw)) = timeout(Duration::from_secs(10), fetch(v2::swarm(v2))).await {
                return Ok(raw);
            }
            return fetch(v1).await;
        }
        fetch(hash).await
    }

    pub(super) async fn listen(self: Arc<Self>, listener: Listener) {
        loop {
            let accepted = tokio::select! {
                _=self.cancel.cancelled()=>return,
                socket=listener.accept()=>socket
            };
            let Ok((socket, addr)) = accepted else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let Ok(permit) = self.incoming.clone().try_acquire_owned() else {
                continue;
            };
            let client = self.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let handshake = async {
                    let mut socket = mse::Stream::accept(socket, &client).await?;
                    let (hash, _, ext) = peer::handshake(&mut socket, client.id).await?;
                    ensure!(socket.swarm.is_none_or(|h| h == hash), "MSE swarm mismatch");
                    Ok::<_, anyhow::Error>((socket, hash, ext))
                };
                let Ok(Ok((socket, hash, ext))) = timeout(Duration::from_secs(8), handshake).await
                else {
                    return;
                };
                let torrent = client
                    .torrents
                    .lock()
                    .values()
                    .find(|t| {
                        t.store.layout.hash == hash || t.store.layout.other_swarm() == Some(hash)
                    })
                    .cloned();
                let Some(t) = torrent else { return };
                let Some(token) = t.progress.lock().active.clone() else {
                    return;
                };
                let mut policy = t.addresses.subscribe();
                tokio::select! {
                    biased;
                    _=token.cancelled()=>(),
                    _=policy.wait_for(|p|p.blocked.contains(&addr))=>(),
                    _=peer::exchange(&client,t,socket,Endpoint::Ip(addr),(hash,ext),false)=>(),
                }
            });
        }
    }

    pub(super) fn launch(self: &Arc<Self>, t: &Arc<Torrent>) {
        let Some(token) = t.progress.lock().active.clone() else {
            return;
        };
        let (client, t) = (self.clone(), t.clone());
        tokio::spawn(async move {
            tokio::select! {
                _=token.cancelled()=>(),
                _=t.rotate_uploads(client.upload_slots)=>(),
                _=client.manage(t.clone())=>(),
            }
        });
    }

    async fn connect_peer(
        &self,
        job: Arc<Torrent>,
        addr: SocketAddr,
        hash: Id20,
    ) -> (SocketAddr, Id20, Instant) {
        let mut connected = false;
        let handshake = async {
            let mut socket = self.dial(addr, hash).await?;
            connected = true;
            let ext = peer::connect(
                &mut socket,
                hash,
                self.id,
                None,
                job.store.layout.other_swarm().filter(|h| *h != hash),
            )
            .await?;
            Ok::<_, anyhow::Error>((socket, ext))
        };
        if let Ok(Ok((socket, ext))) = timeout(Duration::from_secs(8), handshake).await {
            if peer::exchange(self, job, socket, Endpoint::Ip(addr), ext, true)
                .await
                .is_ok()
            {
                return (addr, hash, Instant::now());
            }
        } else {
            let counter = if connected {
                &job.diagnostics.handshake_failures
            } else {
                &job.diagnostics.dial_failures
            };
            counter.fetch_add(1, Ordering::Relaxed);
        }
        (addr, hash, Instant::now() + Duration::from_secs(3))
    }

    async fn manage(self: &Arc<Self>, t: Arc<Torrent>) {
        let l = &t.store.layout;
        t.reports.lock().clear();
        let hashes: Vec<_> = std::iter::once(l.hash).chain(l.other_swarm()).collect();
        let mut policy = t.addresses.subscribe();
        let mut source = self.discover(&hashes, &[], &l.trackers, Some(t.clone()));
        let mut rtc = signaling::Peers::new(self, &hashes, &l.trackers, Some(t.clone()));
        let mut channels = tokio::task::JoinSet::new();
        if let Some(web) = &self.web {
            web.start(&mut channels, self, t.clone());
        }
        let mut referred = HashSet::new();
        let mut known = HashMap::<(SocketAddr, Id20), Instant>::new();
        let mut active = HashSet::new();
        let mut tried = HashSet::new();
        let mut rotation = rotation::Rotation::default();
        let startup = tokio::time::Instant::now() + Duration::from_millis(500);
        let mut probing = self.peer_limit.is_none();
        let mut tick = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(1),
            rotation::PERIOD,
        );
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut tasks = tokio::task::JoinSet::new();
        let mut refresh = true;
        loop {
            if refresh {
                let addresses = policy.borrow_and_update();
                known.retain(|(addr, _), _| !addresses.blocked.contains(addr));
                referred.retain(|(addr, _)| !addresses.blocked.contains(addr));
                for &addr in &addresses.manual {
                    if self.eligible(addr) {
                        for &hash in &hashes {
                            referred.remove(&(addr, hash));
                            known.entry((addr, hash)).or_insert_with(Instant::now);
                        }
                    }
                }
                refresh = false;
            }
            let work = t.work.notified();
            let (healthy, seed, grant, live) = {
                let p = t.progress.lock();
                (
                    p.error.is_none(),
                    p.finished(),
                    p.budget.grant,
                    p.peers.len(),
                )
            };
            let mut retry: Option<Instant> = None;
            // Keep a small outbound budget for seeds behind NAT. Prefer addresses
            // that have waited longest so repeated failures cannot starve new peers.
            let limit = if seed { grant.min(4) } else { grant };
            t.candidates.store(known.len(), Ordering::Relaxed);
            let can_dial = healthy && active.len() < limit && live < grant;
            if can_dial && self.peer_slots.available_permits() == 0 {
                retry = Some(Instant::now() + Duration::from_millis(250));
            } else if can_dial {
                let mut queue: Vec<_> = known
                    .iter()
                    .filter(|((addr, _), _)| !active.contains(addr))
                    .map(|(&(addr, hash), &at)| {
                        (tried.len() < 1024 && tried.contains(&addr), at, addr, hash)
                    })
                    .collect();
                queue.sort_unstable_by_key(|&(tried, at, ..)| (tried, at));
                for (_, at, addr, hash) in queue {
                    if active.len() >= limit {
                        break;
                    }
                    if active.contains(&addr) {
                        continue;
                    }
                    if at > Instant::now() {
                        retry = Some(at);
                        break;
                    }
                    let Ok(slot) = self.peer_slots.clone().try_acquire_owned() else {
                        retry = Some(Instant::now() + Duration::from_millis(250));
                        break;
                    };
                    active.insert(addr);
                    if tried.len() < 1024 {
                        tried.insert(addr);
                    }
                    let (client, job) = (self.clone(), t.clone());
                    let mut watch = policy.clone();
                    tasks.spawn(async move {
                        let _slot = slot;
                        let connection=client.connect_peer(job,addr,hash);
                        tokio::select! {
                            biased;
                            _=watch.wait_for(|p|p.blocked.contains(&addr))=>(addr,hash,Instant::now()),
                            result=connection=>result,
                        }
                    });
                }
            }
            let candidate = tokio::select! {
                _=tokio::time::sleep_until(startup), if probing => {
                    probing = false;
                    self.try_fast_start(&t, known.len());
                    None
                }
                _=tick.tick(), if healthy && !seed && limit > 0 && active.len() == limit
                    && known.len() > limit && tried.len() < 1024 && self.down.rate().is_none() => {
                    let fresh = known.keys().map(|(addr,_)| *addr)
                        .filter(|addr| !tried.contains(addr)).collect::<HashSet<_>>();
                    rotation.review(&t, limit, fresh.len());
                    None
                }
                _=policy.changed()=>{refresh=true;None}
                Some((id,hash,pc))=rtc.recv()=>{
                    let (client,job)=(self.clone(),t.clone());
                    channels.spawn(async move {
                        let mut socket=mse::Stream::plain(pc);
                        let hello=peer::connect(&mut socket,hash,client.id,Some(id),job.store.layout.other_swarm().filter(|h|*h!=hash));
                        if let Ok(Ok(ext))=timeout(Duration::from_secs(20),hello).await{
                            let _=peer::exchange(&client,job,socket,Endpoint::Rtc(id),ext,false).await;
                        }
                    });
                    None
                }
                Some(_)=channels.join_next(), if !channels.is_empty()=>None,
                Some((addr,hash))=source.next()=>{
                    referred.remove(&(addr,hash));
                    Some((addr,hash))
                },
                _=t.pex.found.notified()=>{
                    let current=t.pex.candidates();
                    referred.retain(|key: &(SocketAddr,Id20)| {
                        if current.contains(&key.0) { return true }
                        known.remove(key);
                        false
                    });
                    for addr in current {
                        let key=(addr,l.hash);
                        if known.len()<1024 && self.eligible(addr) && !policy.borrow().blocked.contains(&addr) && !known.contains_key(&key) {
                            known.insert(key,Instant::now());
                            referred.insert(key);
                        }
                    }
                    None
                },
                Some(result)=tasks.join_next(), if !tasks.is_empty()=>{
                    if let Ok((addr,hash,next))=result{
                        active.remove(&addr);
                        if let Some(at) = known.get_mut(&(addr, hash)) {
                            *at = if seed { Instant::now() + Duration::from_secs(180) } else { next };
                        }
                    }
                    None
                }
                _=work=>None,
                _=async {if let Some(at)=retry {tokio::time::sleep_until(at.into()).await}}, if retry.is_some()=>None,
            };
            if let Some((addr, hash)) = candidate
                && self.eligible(addr)
                && !policy.borrow().blocked.contains(&addr)
                && known.len() < 1024
            {
                known.entry((addr, hash)).or_insert_with(Instant::now);
            }
        }
    }
}
