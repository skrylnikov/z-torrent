pub(super) mod priority;
mod rotation;
mod route;

use super::*;
use announce::{TorrentStatsProvider, TrackerComms, TrackerCommsStats, TrackerCommsStatsState};
use futures::FutureExt;
use futures::stream::{self, BoxStream, FuturesUnordered};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use url::Url;
use z_torrent_utp::{UtpSocketUdp, UtpStream};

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

#[cfg_attr(not(feature = "webrtc"), allow(dead_code))]
pub(super) enum Notice {
    Registered(bool),
    Disconnected,
    Demand(SocketAddr),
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

const HEAD_START: Duration = Duration::from_millis(250);

pub(super) const SLOW_BPS: u64 = 250_000;
pub(super) use route::Route;
type Link = (mse::Stream, (Id20, peer::Features));

#[derive(PartialEq)]
enum Outcome {
    Done,
    DialFailed,
    ExchangeFailed,
}

#[derive(Clone, Copy)]
struct Candidate {
    ready: Instant,
    failures: u8,
    seed_wait: bool,
}

impl Candidate {
    fn new() -> Self {
        Self {
            ready: Instant::now(),
            failures: 0,
            seed_wait: false,
        }
    }

    fn retry(&mut self, failed: bool, seed: bool) {
        self.failures = if failed {
            (self.failures + 1).min(5)
        } else {
            0
        };
        self.seed_wait = seed;
        let seconds = if seed {
            180
        } else if failed {
            3 << (self.failures - 1)
        } else {
            0
        };
        self.ready = Instant::now() + Duration::from_secs(seconds);
    }
}

async fn race<T>(
    delay: Duration,
    first: impl Future<Output = Result<T>>,
    second: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::pin!(first);
    tokio::select! {
        biased;
        result = &mut first => return match result {
            Ok(value) => Ok(value),
            Err(_) => second.await,
        },
        _ = tokio::time::sleep(delay) => {}
    }
    tokio::pin!(second);
    futures::future::select_ok([first.left_future(), second.right_future()])
        .await
        .map(|(socket, _)| socket)
}

impl Native {
    fn remember_route(&self, addr: SocketAddr, transport: &str, elapsed: Duration) {
        if !self.tcp || self.utp.is_none() {
            return;
        }
        let mut routes = self.routes.lock();
        if routes.len() >= 1024 && !routes.contains_key(&addr) {
            routes.retain(|_, r| r.preference().is_some());
            if routes.len() >= 1024 {
                let oldest = *routes.iter().min_by_key(|(_, r)| r.learned).unwrap().0;
                routes.remove(&oldest);
            }
        }
        routes
            .entry(addr)
            .or_insert_with(Route::new)
            .handshake(transport == "utp", elapsed);
    }

    async fn tcp_stream(&self, addr: SocketAddr, hash: Id20) -> Result<mse::Stream> {
        let tcp = || async {
            let stream = TcpStream::connect(addr).await?;
            stream.set_nodelay(true)?;
            Ok::<Box<dyn Socket>, anyhow::Error>(Box::new(stream))
        };
        let socket = tcp().await?;
        if self.encryption == Encryption::Off || socket.transport() != "tcp" {
            return Ok(mse::Stream::plain(socket));
        }
        match timeout(Duration::from_secs(4), mse::Stream::initiate(socket, hash)).await {
            Ok(Ok(stream)) => Ok(stream),
            _ if self.encryption == Encryption::Required => bail!("TCP encryption required"),
            _ => Ok(mse::Stream::plain(tcp().await?)),
        }
    }

    pub(super) async fn dial(
        &self,
        addr: SocketAddr,
        hash: Id20,
        upgrade: Option<Id20>,
        job: Option<&Torrent>,
        only: Option<bool>,
    ) -> Result<Link> {
        let connected = &std::sync::atomic::AtomicBool::new(false);
        let attempt = |utp: bool| async move {
            let start = Instant::now();
            let handshake = async {
                let mut socket = if utp {
                    mse::Stream::plain(Box::new(
                        self.utp
                            .as_ref()
                            .context("µTP disabled")?
                            .connect(addr)
                            .await?,
                    ))
                } else {
                    self.tcp_stream(addr, hash).await?
                };
                connected.store(true, Ordering::Relaxed);
                let link = peer::connect(&mut socket, hash, self.id, None, upgrade).await?;
                ensure!(job.is_some() || link.1.extended, "peer lacks BEP 10");
                Ok((socket, link))
            };
            let deadline = Duration::from_secs(8);
            let result = if let Some(t) = job {
                t.diagnostics.transports[usize::from(utp)]
                    .measure(deadline, handshake)
                    .await
            } else {
                timeout(deadline, handshake)
                    .await
                    .map_err(anyhow::Error::from)
                    .and_then(|r| r)
            };
            match &result {
                Ok((stream, _)) => self.remember_route(addr, stream.transport(), start.elapsed()),
                Err(_) => {
                    if let Some(route) = self.routes.lock().get_mut(&addr) {
                        route.failed(utp);
                    }
                }
            }
            result
        };
        let result = if let Some(utp) = only {
            attempt(utp).await
        } else if !self.tcp {
            attempt(true).await
        } else if self.utp.is_none() {
            attempt(false).await
        } else {
            let (first, delay) = self
                .routes
                .lock()
                .get(&addr)
                .copied()
                .and_then(Route::preference)
                .unwrap_or((false, HEAD_START));
            race(delay, attempt(first), attempt(!first)).await
        };
        if result.is_err()
            && let Some(t) = job
        {
            let counter = if connected.load(Ordering::Relaxed) {
                &t.diagnostics.handshake_failures
            } else {
                &t.diagnostics.dial_failures
            };
            counter.fetch_add(1, Ordering::Relaxed);
        }
        result
    }

    pub(super) fn ip_tracker(&self, url: &Url) -> bool {
        (matches!(url.scheme(), "http" | "https")
            || (url.scheme() == "udp" && url.port().is_some()))
            && match url.host() {
                Some(url::Host::Ipv4(ip)) => {
                    !self.public_trackers_only || ports::external(ip.into())
                }
                Some(url::Host::Ipv6(ip)) => {
                    !self.public_trackers_only || ports::external(ip.into())
                }
                Some(url::Host::Domain(_)) => true,
                None => false,
            }
    }

    pub(super) fn dht_peers(
        &self,
        hash: Id20,
        torrent: Option<&Arc<Torrent>>,
    ) -> BoxStream<'static, SocketAddr> {
        let mut streams = stream::SelectAll::new();
        for (index, dht) in self.dht.iter().enumerate() {
            let source = dht.listen_addr().ip();
            let listen = self.listen.ip();
            let reachable = source.is_unspecified()
                || source == listen
                || (listen.is_unspecified() && (listen.is_ipv6() || source.is_ipv4()));
            let announce =
                (reachable && torrent.is_some() && self.upload_slots > 0).then_some(self.announce);
            let job = torrent.map(Arc::downgrade);
            let dht = dht.clone();
            streams.push(
                stream::once(async move {
                    if index != 0 {
                        tokio::time::sleep(Duration::from_millis(250 * index as u64)).await;
                    }
                    dht.get_peers_with_seed(hash, announce, move || {
                        job.as_ref()
                            .and_then(|w| w.upgrade())
                            .is_some_and(|t| t.progress.lock().bytes == t.store.layout.size)
                    })
                })
                .flatten()
                .boxed(),
            );
        }
        streams.boxed()
    }

    fn sources(
        &self,
        hash: Id20,
        urls: &[String],
        torrent: Option<Arc<Torrent>>,
    ) -> BoxStream<'static, SocketAddr> {
        let mut sources = stream::SelectAll::<BoxStream<'static, SocketAddr>>::new();
        let private = torrent.as_ref().is_some_and(|t| t.store.layout.private);
        if !private && !self.dht.is_empty() {
            sources.push(self.dht_peers(hash, torrent.as_ref()));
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
                .filter(|url| self.ip_tracker(url))
                .collect();
            let mut http = http.clone();
            if private {
                http.preferences = None;
            }
            if let Some(s) = TrackerComms::start(
                hash,
                self.id,
                trackers,
                stats,
                None,
                self.announce,
                http,
                udp.clone(),
                self.public_trackers_only,
                self.tracker_retries.clone(),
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
        self.resolve_observed(uri, peers, &AtomicUsize::new(0))
            .await
    }

    pub(super) async fn resolve_observed(
        &self,
        uri: &str,
        peers: &[SocketAddr],
        exchanges: &AtomicUsize,
    ) -> Result<(Vec<u8>, Option<SocketAddr>, Option<Vec<usize>>)> {
        let mut network = self.recovery.subscribe();
        loop {
            tokio::select! {
                _ = network.changed() => continue,
                result = self.resolve_once(uri, peers, exchanges) => return result,
            }
        }
    }

    async fn resolve_once(
        &self,
        uri: &str,
        peers: &[SocketAddr],
        exchanges: &AtomicUsize,
    ) -> Result<(Vec<u8>, Option<SocketAddr>, Option<Vec<usize>>)> {
        ensure!(uri.starts_with("magnet:?"), "expected magnet URI");
        let pinned;
        let uri = if let Some(source) = update::Source::parse(uri)? {
            pinned = source.resolve(self, uri).await?.magnet;
            &pinned
        } else {
            uri
        };
        let magnet = Magnet::parse(uri)?;
        let hashes: Vec<_> = magnet
            .as_id20()
            .into_iter()
            .chain(magnet.as_id32().map(v2::swarm))
            .collect();
        let mut source = self.discover(&hashes, peers, &magnet.trackers, None);
        let magnet = &magnet;
        let mut attempts = FuturesUnordered::new();
        let mut retries = FuturesUnordered::new();
        let attempt = |addr, hash, round: usize| {
            async move {
                let bytes = timeout(
                    Duration::from_secs(20),
                    self.lookup_metadata(addr, hash, magnet, exchanges),
                )
                .await;
                (Some((addr, hash, round)), bytes)
            }
            .boxed()
        };
        let mut seen = HashSet::new();
        let mut rtc = signaling::Peers::new(self, &hashes, &magnet.trackers, None);
        let mut rtc_open = true;
        let mut ended = false;
        while !ended || rtc_open || !attempts.is_empty() || !retries.is_empty() {
            tokio::select! {
                next=source.next(), if !ended && attempts.len()<8=>{
                    let Some((addr,hash))=next else{ended=true;continue};
                    if !self.eligible(addr)||!seen.insert(addr){continue;}
                    ensure!(seen.len()<=1024,"metadata peer limit exceeded");
                    attempts.push(attempt(addr,hash,0));
                }
                _=self.cancel.cancelled()=>bail!("session closed"),
                Some((addr,hash,round))=retries.next(), if attempts.len()<8 && !retries.is_empty()=>{
                    attempts.push(attempt(addr,hash,round));
                }
                next=rtc.recv(), if rtc_open && attempts.len()<8=>{
                    let Some((remote,hash,pc))=next else{rtc_open=false;continue};
                    let id=rtc.id;
                    attempts.push(async move{
                        let bytes=timeout(Duration::from_secs(20),peer::metadata_on(mse::Stream::plain(pc),hash,id,Some(remote),magnet)).await;
                        (None,bytes)
                    }.boxed());
                }
                Some((peer,result))=attempts.next(), if !attempts.is_empty()=>{
                    if let Ok(Ok(raw))=result && Layout::parse(&raw,&self.root).is_ok(){
                        return Ok((webseed::from_magnet(raw,uri)?,peer.map(|p|p.0),magnet.get_select_only()));
                    }
                    // Backoff must not occupy one of the eight lookup slots.
                    if let Some((addr, hash, round)) = peer
                        && let Some(&delay) = [1, 4, 16].get(round)
                    {
                        retries.push(async move {
                            tokio::time::sleep(Duration::from_secs(delay)).await;
                            (addr, hash, round + 1)
                        });
                    }
                }
            }
        }
        bail!("no peer supplied valid metadata")
    }

    pub(super) async fn lookup_metadata(
        &self,
        addr: SocketAddr,
        hash: Id20,
        magnet: &Magnet,
        exchanges: &AtomicUsize,
    ) -> Result<Vec<u8>> {
        struct Exchange<'a>(&'a AtomicUsize);
        impl Drop for Exchange<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        let fetch = |swarm| async move {
            let upgrade = magnet.as_id32().map(v2::swarm).filter(|h| *h != swarm);
            let (socket, (_, features)) = self.dial(addr, swarm, upgrade, None, None).await?;
            let utp = socket.transport() == "utp";
            exchanges.fetch_add(1, Ordering::Relaxed);
            let _exchange = Exchange(exchanges);
            let result = peer::fetch_metadata(socket, features, magnet, Some((self, addr))).await;
            if result.is_err()
                && let Some(route) = self.routes.lock().get_mut(&addr)
            {
                route.failed(utp);
            }
            result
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
            let mut network = self.recovery.subscribe();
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
                drop(_permit);
                let torrent = client.torrents.lock().by_swarm(hash);
                let Some(t) = torrent else { return };
                let Some(token) = t.progress.lock().active.clone() else {
                    return;
                };
                let mut policy = t.addresses.subscribe();
                let mut epoch = t.tracker_epoch.subscribe();
                tokio::select! {
                    biased;
                    _=network.changed()=>(),
                    _=epoch.changed()=>(),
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
        let mut network = self.recovery.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = token.cancelled() => break,
                    _ = network.changed() => continue,
                    _ = t.rotate_uploads(client.upload_slots) => break,
                    _ = client.manage(t.clone()) => break,
                }
            }
        });
    }

    async fn connect_peer(
        &self,
        job: Arc<Torrent>,
        addr: SocketAddr,
        hash: Id20,
        punch: bool,
    ) -> Outcome {
        let upgrade = job.store.layout.other_swarm().filter(|h| *h != hash);
        let Ok(mut link) = self
            .dial(addr, hash, upgrade, Some(&job), punch.then_some(true))
            .await
        else {
            return Outcome::DialFailed;
        };
        loop {
            let utp = link.0.transport() == "utp";
            let exchange =
                peer::exchange(self, job.clone(), link.0, Endpoint::Ip(addr), link.1, true);
            link = tokio::select! {
                biased;
                result = exchange => {
                    if result.is_ok() { return Outcome::Done; }
                    if let Some(route) = self.routes.lock().get_mut(&addr) { route.failed(utp); }
                    return Outcome::ExchangeFailed;
                }
                next = self.alternate(&job, addr, hash, utp), if self.tcp && self.utp.is_some() => next,
            };
        }
    }

    async fn manage(self: &Arc<Self>, t: Arc<Torrent>) {
        let l = &t.store.layout;
        t.reports.lock().clear();
        *t.tracker_addresses.lock() = [None; 2];
        use rand::seq::SliceRandom;
        let mut urls = l.trackers.clone();
        for tier in &l.tiers {
            urls[tier.clone()].shuffle(&mut rand::rng());
        }
        urls.retain(|s| {
            Url::parse(s).is_ok_and(|url| {
                url.host().is_some()
                    && match url.scheme() {
                        "ws" | "wss" => self.webrtc_backend().is_some() && s.len() <= 4096,
                        _ => self.trackers.is_some() && self.ip_tracker(&url),
                    }
            })
        });
        // Public WebTorrent signaling has its own fallback timer alongside IP discovery.
        let ws = urls
            .iter()
            .filter(|s| s.starts_with("ws:") || s.starts_with("wss:"))
            .count();
        let rotate = urls.len() > 1 && (l.private || ws == 0 || ws == urls.len());
        let mut index = 0;
        let mut failures = 0;
        let selected = |i: usize| if rotate { &urls[i..=i] } else { &urls[..] };
        let hashes: Vec<_> = std::iter::once(l.hash).chain(l.other_swarm()).collect();
        let mut policy = t.addresses.subscribe();
        let mut rtc = signaling::Peers::new(self, &hashes, selected(index), Some(t.clone()));
        let mut notices = rtc.notices.take();
        let mut paired = notices.is_some();
        let mut fallback = paired.then(|| tokio::time::Instant::now() + Duration::from_secs(5));
        let mut source = self.discover(
            &hashes,
            &[],
            if paired { &[] } else { selected(index) },
            Some(t.clone()),
        );
        let mut channels = tokio::task::JoinSet::new();
        if let Some(web) = &self.web {
            web.start(&mut channels, self, t.clone());
        }
        let mut referred = HashSet::new();
        let mut known = HashMap::<(SocketAddr, Id20), Candidate>::new();
        let mut active = HashSet::new();
        let mut tried = HashSet::new();
        let mut rotation = rotation::Rotation::default();
        let startup = tokio::time::Instant::now() + Duration::from_millis(500);
        let mut probing = self.peer_limit.is_none() && !t.store.read_only;
        let mut tick = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(1),
            rotation::PERIOD,
        );
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut tasks = tokio::task::JoinSet::new();
        let mut refresh = true;
        t.pex.punches.lock().clear();
        let mut punches = Vec::new();
        loop {
            if refresh {
                let addresses = policy.borrow_and_update();
                known.retain(|(addr, _), _| !addresses.blocked.contains(addr));
                referred.retain(|(addr, _)| !addresses.blocked.contains(addr));
                for &addr in &addresses.manual {
                    if self.eligible(addr) {
                        for &hash in &hashes {
                            referred.remove(&(addr, hash));
                            known.entry((addr, hash)).or_insert_with(Candidate::new);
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
            let reserve = if seed { self.session_peer_limit / 4 } else { 0 };
            if can_dial && !seed && self.peer_slots.available_permits() == 0 {
                retry = Some(Instant::now() + Duration::from_millis(250));
            } else if can_dial {
                let now = Instant::now();
                let local = self.peer_addresses(&t);
                let routes = self.routes.lock();
                let mut queue: Vec<_> = known
                    .iter()
                    .filter(|((addr, _), _)| !active.contains(addr))
                    .filter_map(|(&(addr, hash), candidate)| {
                        let at = candidate.ready;
                        // A wider selection can turn a seed back into a downloader.
                        if at > now && (seed || !candidate.seed_wait) {
                            retry = Some(retry.map_or(at, |r| r.min(at)));
                            return None;
                        }
                        // Give proven routes a bounded lead, keeping older candidates eligible.
                        let lead = routes
                            .get(&addr)
                            .copied()
                            .and_then(Route::preference)
                            .map_or(Duration::ZERO, |(_, delay)| Duration::from_secs(1) - delay);
                        Some((
                            tried.len() < 1024 && tried.contains(&addr),
                            std::cmp::Reverse(
                                (now.saturating_duration_since(at) + lead).as_millis() / 250,
                            ),
                            std::cmp::Reverse(priority::rank(local, addr)),
                            at.checked_sub(lead).unwrap_or(at),
                            addr,
                            hash,
                        ))
                    })
                    .collect();
                drop(routes);
                queue.sort_unstable_by_key(|&(tried, age, rank, at, ..)| (tried, age, rank, at));
                let direct = queue
                    .into_iter()
                    .map(|(.., addr, hash)| (addr, hash, false));
                let requested = punches.drain(..).map(|addr| (addr, l.hash, true));
                for (addr, hash, punch) in requested.chain(direct) {
                    if punch
                        && (!self.eligible(addr)
                            || policy.borrow().blocked.contains(&addr)
                            || t.progress.lock().peers.contains_key(&Endpoint::Ip(addr)))
                    {
                        continue;
                    }
                    if active.len() >= limit {
                        break;
                    }
                    if active.contains(&addr) {
                        continue;
                    }
                    // Background seed probes leave room for incoming connections.
                    let slot = self.peer_slots.clone().try_acquire_owned();
                    let Some(slot) = slot
                        .ok()
                        .filter(|_| self.peer_slots.available_permits() >= reserve)
                    else {
                        let delay = if seed {
                            Duration::from_millis(rand::random_range(1000..5000))
                        } else {
                            Duration::from_millis(250)
                        };
                        retry = Some(now + delay);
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
                        let connection = client.connect_peer(job, addr, hash, punch);
                        let outcome = tokio::select! {
                            biased;
                            _=watch.wait_for(|p|p.blocked.contains(&addr))=>Outcome::Done,
                            result=connection=>result,
                        };
                        (addr, hash, outcome, punch)
                    });
                }
            }
            punches.clear();
            let candidate = tokio::select! {
                _=t.tracker_changed.notified(), if rotate => {
                    let url = Url::parse(&urls[index]).unwrap();
                    let state = t.reports.lock().get(&url).copied();
                    if !matches!(state, Some(api::TrackerState::Failed(_))) {
                        failures = 0;
                        continue;
                    }
                    failures += 1;
                    let wait = |i:usize| {
                        let url=Url::parse(&urls[i]).unwrap();
                        hashes.iter().map(|h|self.tracker_retries.remaining(&url,Some(*h))).min().unwrap()
                    };
                    // Pace full passes with ordinary backoff, unless this tracker is blocked.
                    if failures >= urls.len() {
                        failures = 0;
                        if wait(index).is_zero() { continue; }
                    }
                    let mut next=index;
                    let mut earliest=Duration::MAX;
                    for offset in 1..=urls.len(){
                        let i=(index+offset)%urls.len();
                        let delay=wait(i);
                        if delay<earliest {next=i;earliest=delay;}
                        if delay.is_zero(){break}
                    }
                    if next==index {continue;}
                    if l.private {
                        t.tracker_epoch.send_replace(());
                        tasks.shutdown().await;
                        channels.shutdown().await;
                        known.clear();
                        active.clear();
                        tried.clear();
                        if let Some(web) = &self.web {
                            web.start(&mut channels, self, t.clone());
                        }
                    }
                    index = next;
                    t.reports.lock().remove(&Url::parse(&urls[index]).unwrap());
                    source = self.discover(&hashes, &[], selected(index), Some(t.clone()));
                    rtc = signaling::Peers::new(self, &hashes, selected(index), Some(t.clone()));
                    None
                }
                _=t.pex.punch_ready.notified()=>{
                    std::mem::swap(&mut punches,&mut t.pex.punches.lock());
                    None
                }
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
                _ = async { tokio::time::sleep_until(fallback.unwrap()).await }, if fallback.is_some() => {
                    fallback = None;
                    paired = false;
                    source = self.discover(&hashes, &[], selected(index), Some(t.clone()));
                    None
                }
                notice = async { notices.as_mut().unwrap().recv().await }, if notices.is_some() => {
                    match notice {
                        Some(Notice::Demand(addr)) => {
                            self.events.push(t.id, "peer_demand", json!({}));
                            if ports::external(addr.ip()) && self.eligible(addr) && !policy.borrow().blocked.contains(&addr) {
                                if let Some(candidate) = known.get_mut(&(addr, l.hash)) {
                                    candidate.ready = Instant::now();
                                }
                                Some((addr, l.hash))
                            } else { None }
                        }
                        Some(Notice::Disconnected) => {
                            // Give one shared reconnect a chance before starting thousands of HTTP requests.
                            if paired && fallback.is_none() {
                                fallback = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                            }
                            None
                        }
                        value => {
                            if value.is_none() { notices = None; }
                            let registered = matches!(value, Some(Notice::Registered(true)));
                            fallback = None;
                            if registered && let Some(url) = urls.iter().find(|url| url.starts_with("http")) {
                                t.reports.lock().insert(Url::parse(url).unwrap(), api::TrackerState::Success);
                            }
                            if registered != paired {
                                paired = registered;
                                source = self.discover(&hashes, &[], if paired { &[] } else { selected(index) }, Some(t.clone()));
                            }
                            None
                        }
                    }
                }
                Some((id,hash,pc))=rtc.recv()=>{
                    let (client,job)=(self.clone(),t.clone());
                    channels.spawn(async move {
                        let mut socket=mse::Stream::plain(pc);
                        let hello=peer::connect(&mut socket,hash,client.id,Some(id),job.store.layout.other_swarm().filter(|h|*h!=hash));
                        if let Ok(ext)=job.diagnostics.transports[2].measure(Duration::from_secs(20),hello).await{
                            let _=peer::exchange(&client,job,socket,Endpoint::Rtc(id),ext,false).await;
                        } else {
                            job.diagnostics.handshake_failures.fetch_add(1, Ordering::Relaxed);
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
                            known.insert(key,Candidate::new());
                            referred.insert(key);
                        }
                    }
                    None
                },
                Some(result)=tasks.join_next(), if !tasks.is_empty()=>{
                    if let Ok((addr,hash,outcome,punch))=result{
                        active.remove(&addr);
                        if outcome == Outcome::DialFailed && !punch && self.utp.is_some()
                            && self.pex && !l.private && !policy.borrow().blocked.contains(&addr) {
                            t.pex.rendezvous(addr);
                        }
                        if let Some(candidate) = known.get_mut(&(addr, hash)) {
                            candidate.retry(outcome != Outcome::Done,t.progress.lock().finished());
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
                known.entry((addr, hash)).or_insert_with(Candidate::new);
            }
        }
    }
}

#[tokio::test]
async fn staggered_dials_keep_the_first_success() {
    use std::future::pending;
    assert_eq!(
        race(HEAD_START, async { Ok(1) }, async {
            panic!("unnecessary fallback")
        })
        .await
        .unwrap(),
        1
    );
    let fail = || async { bail!("refused") };
    assert_eq!(
        timeout(
            Duration::from_millis(100),
            race(HEAD_START, fail(), async { Ok(2) })
        )
        .await
        .unwrap()
        .unwrap(),
        2
    );
    assert_eq!(
        race(HEAD_START, pending(), async { Ok(3) }).await.unwrap(),
        3
    );
    assert_eq!(
        race(
            HEAD_START,
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                Ok(4)
            },
            fail()
        )
        .await
        .unwrap(),
        4
    );
    assert!(race::<i32>(HEAD_START, fail(), fail()).await.is_err());
}

#[test]
fn route_expiry_and_failure_backoff() {
    let mut route = Route::new();
    route.handshake(true, HEAD_START);
    assert_eq!(route.preference(), Some((true, HEAD_START)));
    route.learned -= Duration::from_secs(601);
    assert_eq!(route.preference(), None);
    let mut peer = Candidate::new();
    for seconds in [3, 6, 12, 24, 48, 48] {
        let before = Instant::now();
        peer.retry(true, false);
        assert!(peer.ready >= before + Duration::from_secs(seconds));
        assert!(peer.ready <= Instant::now() + Duration::from_secs(seconds));
    }
    peer.retry(false, false);
    assert_eq!(peer.failures, 0);
    assert!(peer.ready <= Instant::now());
}
