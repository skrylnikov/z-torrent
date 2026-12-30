//! WebTorrent signaling lives as long as discovery. Established channels
//! belong to the swarm and can outlive a tracker reconnect.
use super::*;
use crate::binary;
use futures::SinkExt;
use futures::stream::FuturesUnordered;
use rtc::{Peer as Channel, Settings};
use std::sync::Weak;
use tokio::{sync::mpsc, task::JoinSet, time::sleep_until};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use url::Url;

const GATHER: Duration = Duration::from_secs(15);
type Peer = (Id20, Id20, Channel);

pub(super) struct Peers {
    pub id: Id20,
    pub notices: Option<tokio::sync::mpsc::Receiver<network::Notice>>,
    rx: mpsc::Receiver<Peer>,
    _tasks: JoinSet<()>,
}

impl Peers {
    pub async fn recv(&mut self) -> Option<(Id20, Id20, Box<dyn network::Socket>)> {
        let (id, hash, channel) = self.rx.recv().await?;
        Some((id, hash, channel.socket()))
    }

    pub fn new(
        n: &Native,
        hashes: &[Id20],
        urls: &[String],
        torrent: Option<Arc<Torrent>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel(8);
        let mut tasks = JoinSet::new();
        let mut notices = None;
        // A metadata-only connection can still be closing when add starts the swarm.
        let id = if torrent.is_some() {
            n.id
        } else {
            Id20::new(rand::random())
        };
        if let Some(settings) = &n.rtc {
            let defer = !settings.low_latency
                && (n.tcp || n.utp.is_some())
                && urls
                    .iter()
                    .any(|url| matches!(url.split_once(':'), Some(("http" | "https" | "udp", _))));
            let mut seen = HashSet::new();
            for url in urls
                .iter()
                .take(64)
                .filter_map(|s| Url::parse(s).ok())
                .filter(|url| {
                    matches!(url.scheme(), "ws" | "wss")
                        && url.as_str().len() <= 4096
                        && seen.insert(url.clone())
                })
                .take(4)
            {
                for &swarm in hashes {
                    let library = if hashes.len() == 1
                        && torrent
                            .as_ref()
                            .is_some_and(|t| t.store.read_only && !t.store.layout.private)
                        && paired(&url, urls)
                        && n.upload_slots > 0
                        && n.announce != 0
                        && (n.tcp || n.utp.is_some())
                    {
                        let (notify, rx) = mpsc::channel(8);
                        notices = Some(rx);
                        Some((
                            notify,
                            Library {
                                port: n.announce,
                                bind: n.listen.ip(),
                                tcp: n.tcp,
                                utp: n.utp.is_some(),
                                upload: n.up.rate().map_or(0, NonZeroU32::get),
                                limit: n.session_peer_limit,
                                slots: n.peer_slots.clone(),
                            },
                        ))
                    } else {
                        None
                    };
                    let tracker = Tracker {
                        library,
                        sockets: if torrent.as_ref().is_some_and(|t| !t.store.layout.private) {
                            n.sockets.clone()
                        } else {
                            Arc::default()
                        },
                        playback: settings.low_latency && torrent.is_some(),
                        swarm,
                        settings: settings.clone(),
                        down: n.down.clone(),
                        tx: tx.clone(),
                        torrent: torrent.clone(),
                        hash: binary(&swarm.0),
                        id,
                    };
                    let delay = defer && tracker.library.is_none();
                    tasks.spawn(tracker.run(url.clone(), delay));
                }
            }
        }
        Self {
            id,
            rx,
            _tasks: tasks,
            notices,
        }
    }
}

fn decode_id(value: &Value) -> Option<Id20> {
    let mut chars = value.as_str()?.chars();
    let mut bytes = [0; 20];
    for b in &mut bytes {
        *b = u8::try_from(chars.next()?).ok()?;
    }
    chars.next().is_none().then(|| Id20::new(bytes))
}

// Combine only the exact root WS and /announce pair. Never suppress passkey or third-party URLs.
fn paired(ws: &Url, urls: &[String]) -> bool {
    if urls.len() != 2
        || ws.path() != "/"
        || ws.query().is_some()
        || ws.fragment().is_some()
        || !ws.username().is_empty()
        || ws.password().is_some()
    {
        return false;
    }
    let mut http = ws.clone();
    if http
        .set_scheme(if ws.scheme() == "wss" {
            "https"
        } else {
            "http"
        })
        .is_err()
    {
        return false;
    }
    http.set_path("/announce");
    urls.iter().any(|u| u == http.as_str())
}

#[derive(Clone)]
struct Library {
    bind: std::net::IpAddr,
    port: u16,
    tcp: bool,
    utp: bool,
    upload: u32,
    limit: usize,
    slots: Arc<Semaphore>,
}

impl Library {
    fn connections(&self) -> u32 {
        (self.limit - self.slots.available_permits()).min(u32::MAX as usize) as u32
    }
}

type Channels = HashMap<(Url, bool), mpsc::WeakSender<Command>>;
#[derive(Default)]
pub(super) struct Sockets(Mutex<Channels>);

type Ready = tokio::sync::oneshot::Sender<(std::net::Ipv4Addr, bool)>;

enum Command {
    Join(Id20, mpsc::Sender<Value>, Ready),
    Send(Value),
}

struct Tracker {
    library: Option<(mpsc::Sender<network::Notice>, Library)>,
    sockets: Arc<Sockets>,
    playback: bool,
    down: Arc<Limit>,
    settings: Settings,
    tx: mpsc::Sender<Peer>,
    torrent: Option<Arc<Torrent>>,
    hash: String,
    swarm: Id20,
    id: Id20,
}

struct Offer {
    id: Id20,
    pc: Channel,
    expires: Instant,
}

struct Answer {
    offer: Id20,
    remote: Id20,
    pc: Channel,
    sdp: String,
}

async fn answer(offer: Id20, remote: Id20, mut pc: Channel) -> Option<Answer> {
    let sdp = timeout(GATHER, pc.local()).await.ok()?.ok()?;
    Some(Answer {
        offer,
        remote,
        pc,
        sdp,
    })
}

fn behind_target(received: u64, playback: Option<u32>, limit: Option<NonZeroU32>) -> bool {
    let mut target = playback.map(u64::from).unwrap_or(network::SLOW_BPS);
    if let Some(cap) = limit {
        target = target.min(u64::from(cap.get()) * 4 / 5);
    }
    received < 3 * target
}

impl Tracker {
    async fn run(mut self, url: Url, defer: bool) {
        if defer {
            tokio::time::sleep(Duration::from_millis(750)).await;
            if let Some(t) = &self.torrent {
                let mut slow = false;
                loop {
                    let before = t.received.load(Ordering::Relaxed);
                    let disconnected = t.wait(&t.work, |p| {
                        p.finished()
                            || !p
                                .peers
                                .keys()
                                .any(|e| matches!(e, network::Endpoint::Ip(_)))
                    });
                    match timeout(Duration::from_secs(3), disconnected).await {
                        Ok(Ok(())) => break,
                        Ok(Err(_)) => return,
                        Err(_) => {}
                    }
                    let received = t.received.load(Ordering::Relaxed).saturating_sub(before);
                    let p = t.progress.lock();
                    let ahead = &p.picker.ahead;
                    let playing = !p.picker.reads.is_empty() || ahead.range().is_some();
                    let playback = ahead.rate().filter(|_| playing);
                    let behind = behind_target(received, playback, self.down.rate());
                    if slow && behind {
                        break;
                    }
                    slow = behind;
                }
            }
        }
        let host = self.settings.host;
        let mut delay = 1;
        loop {
            let start = Instant::now();
            self.settings.host = host;
            let result = self.session(&url).await;
            if let Some((tx, _)) = &self.library {
                let _ = tx.send(network::Notice::Disconnected).await;
            }
            if let Err(error) = result {
                let reason = error
                    .downcast_ref::<api::TrackerFailure>()
                    .copied()
                    .unwrap_or(api::TrackerFailure::Connect);
                self.report(&url, api::TrackerState::Failed(reason));
                tracing::debug!("WebTorrent tracker disconnected");
            }
            if start.elapsed() > Duration::from_secs(60) {
                delay = 1;
            }
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(60);
        }
    }

    fn announce(&self) -> Value {
        let (left, downloaded, uploaded, partial) =
            self.torrent.as_ref().map_or((1, 0, 0, false), |t| {
                let p = t.progress.lock();
                let bytes = p.bytes;
                (
                    t.store.layout.size - bytes,
                    bytes,
                    t.uploaded.load(Ordering::Relaxed),
                    p.partial_seed(&t.store.layout),
                )
            });
        let mut msg = json!({"action":"announce","info_hash":self.hash,"peer_id":binary(&self.id.0),
            "left":left,"downloaded":downloaded,"uploaded":uploaded,"numwant":0});
        if partial {
            msg["event"] = json!("paused");
        }
        msg
    }

    async fn offer(&self, available: bool) -> Option<(Offer, String)> {
        if !available
            || self
                .torrent
                .as_ref()
                .is_some_and(|t| t.progress.lock().bytes == t.store.layout.size)
        {
            return None;
        }
        let mut pc = self.settings.peer(true).ok()?;
        let sdp = timeout(GATHER, pc.local()).await.ok()?.ok()?;
        let offer = Offer {
            id: Id20::new(rand::random()),
            pc,
            expires: Instant::now() + Duration::from_secs(30),
        };
        Some((offer, sdp))
    }

    async fn completed(&self) -> Result<()> {
        let t = self.torrent.as_ref().context("metadata lookup")?;
        t.wait(&t.changed, |p| p.bytes == t.store.layout.size).await
    }

    fn report(&self, url: &Url, state: api::TrackerState) {
        if let Some(t) = &self.torrent {
            t.reports.lock().insert(url.clone(), state);
            t.tracker_changed.notify_one();
        }
    }

    async fn session(&mut self, url: &Url) -> Result<()> {
        let socket = {
            let mut sockets = self.sockets.0.lock();
            let library = self.library.as_ref().map(|(_, advert)| advert.clone());
            let key = (url.clone(), library.is_some());
            if let Some(tx) = sockets
                .get(&key)
                .and_then(|tx| tx.upgrade())
                .filter(|tx| !tx.is_closed())
            {
                tx
            } else {
                sockets.retain(|_, tx| tx.strong_count() > 0);
                let (tx, rx) = mpsc::channel(256);
                sockets.insert(key, tx.downgrade());
                let url = url.clone();
                let public_only = self.settings.public_trackers_only;
                let id = self.id;
                tokio::spawn(async move {
                    if dispatch(&url, public_only, id, library, rx).await.is_err() {
                        tracing::debug!("WebTorrent connection ended");
                    }
                });
                tx
            }
        };
        let (tx, mut incoming) = mpsc::channel(8);
        let (host, local) = tokio::sync::oneshot::channel();
        socket
            .send(Command::Join(self.swarm, tx, host))
            .await
            .map_err(|_| anyhow::anyhow!("tracker disconnected"))?;
        let (host, batch) = local.await?;
        self.settings.host.get_or_insert(host);
        if let Some((tx, _)) = &self.library {
            tx.send(network::Notice::Registered(batch)).await?;
            if batch {
                self.report(url, api::TrackerState::Success);
            }
        }
        let mut active = HashMap::<Id20, (Id20, Weak<rtc::Signals>)>::new();
        // Keep receiving ICE candidates and answers during local gathering.
        let mut answers = FuturesUnordered::new();
        let mut offers = FuturesUnordered::new();
        let mut pending = Vec::<Offer>::new();
        let mut retry = None;
        let mut interval = Duration::from_secs(120);
        let mut next = Instant::now();
        let mut started = false;
        let mut complete = false;
        loop {
            active.retain(|_, (_, h)| h.strong_count() != 0);
            let expires = pending.iter().map(|o| o.expires).min().unwrap_or(next);
            let msg = tokio::select! {
                _ = sleep_until(next.into()), if !batch && offers.is_empty() => {
                    offers.push(self.offer(pending.is_empty()));
                    continue;
                }
                // One extra offer for a missed answer. Keep slow ICE and TCP attempts alive.
                _ = sleep_until(retry.unwrap_or(next).into()), if retry.is_some() && offers.is_empty() => {
                    retry = None;
                    if pending.len() == 1 && active.is_empty()
                        && self.torrent.as_ref().is_some_and(|t| {
                            let p = t.progress.lock();
                            !p.finished() && p.peers.is_empty()
                        }) {
                        offers.push(self.offer(true));
                    }
                    continue;
                }
                Some(result) = offers.next(), if !offers.is_empty() => {
                    let mut msg = self.announce();
                    if !started {
                        if self.playback && result.is_some() {
                            retry = Some(Instant::now() + Duration::from_secs(3));
                        }
                        if msg["event"].is_null() {msg["event"] = json!("started");}
                        complete = msg["left"] == 0;
                        started = true;
                    }
                    if let Some((offer,sdp)) = result {
                        msg["numwant"] = json!(1);
                        msg["offers"] = json!([{"offer_id":binary(&offer.id.0),"offer":{"type":"offer","sdp":sdp}}]);
                        pending.push(offer);
                    }
                    timeout(GATHER,socket.send(Command::Send(msg))).await?.map_err(|_|anyhow::anyhow!("tracker disconnected"))?;
                    next = Instant::now() + interval;
                    continue;
                }
                _ = sleep_until(expires.into()), if !pending.is_empty() => {
                    pending.retain(|o| o.expires > Instant::now());
                    continue;
                }
                result = self.completed(), if started && !complete && self.torrent.is_some() => {
                    result?;
                    complete = true;
                    let mut msg = self.announce();
                    msg["event"] = json!("completed");
                    timeout(GATHER,socket.send(Command::Send(msg))).await?.map_err(|_|anyhow::anyhow!("tracker disconnected"))?;
                    continue;
                }
                Some(result) = answers.next(), if !answers.is_empty() => {
                    if let Some(Answer {offer, remote, pc, sdp}) = result {
                        let mut msg = self.announce();
                        msg["to_peer_id"] = json!(binary(&remote.0));
                        msg["offer_id"] = json!(binary(&offer.0));
                        msg["answer"] = json!({"type":"answer","sdp":sdp});
                        timeout(GATHER,socket.send(Command::Send(msg))).await?.map_err(|_|anyhow::anyhow!("tracker disconnected"))?;
                        let _ = self.tx.try_send((remote,self.swarm,pc));
                    }
                    continue;
                }
                frame = incoming.recv() => frame.context("tracker closed")?,
            };
            if !msg["failure reason"].is_null() {
                return Err(anyhow::anyhow!("tracker rejected announce")
                    .context(api::TrackerFailure::Rejected));
            }
            if batch
                && msg["action"] == "demand"
                && let Some((tx, _)) = &self.library
                && let Some(addr) = msg["peer"].as_str().and_then(|a| a.parse().ok())
            {
                let _ = tx.try_send(network::Notice::Demand(addr));
                continue;
            }
            if msg["action"] != "announce" || msg["info_hash"] != self.hash {
                continue;
            }
            self.report(url, api::TrackerState::Success);
            if let Some(seconds) = msg["interval"].as_u64() {
                interval = Duration::from_secs(seconds.clamp(5, 1800));
                next = Instant::now() + interval;
            }
            let (Some(remote), Some(offer)) =
                (decode_id(&msg["peer_id"]), decode_id(&msg["offer_id"]))
            else {
                continue;
            };
            if remote == self.id {
                continue;
            }
            if let Some((id, h)) = active.get(&offer) {
                let candidate = &msg["candidate"]["candidate"];
                if remote == *id
                    && let Some(h) = h.upgrade()
                    && let Some(line) = candidate
                        .as_str()
                        .or_else(|| candidate["candidate"].as_str())
                {
                    h.candidate(line);
                }
                continue;
            }
            if active.values().any(|(id, _)| *id == remote) {
                continue;
            }
            if msg["answer"]["type"] == "answer"
                && let Some(sdp) = msg["answer"]["sdp"].as_str()
                && let Some(index) = pending.iter().position(|o| o.id == offer)
                && let pc = pending.swap_remove(index).pc
                && pc.remote(sdp, false).is_ok()
            {
                active.insert(offer, (remote, pc.signal()));
                let _ = self.tx.try_send((remote, self.swarm, pc));
            } else if answers.len() < 4
                && msg["offer"]["type"] == "offer"
                && let Some(sdp) = msg["offer"]["sdp"].as_str()
                && let Ok(pc) = self.settings.peer(false)
                && pc.remote(sdp, true).is_ok()
            {
                active.insert(offer, (remote, pc.signal()));
                answers.push(answer(offer, remote, pc));
            }
        }
    }
}

// One transport per public tracker and session. Private swarms and metadata lookups stay isolated.
async fn dispatch(
    url: &Url,
    public_only: bool,
    id: Id20,
    library: Option<Library>,
    mut commands: mpsc::Receiver<Command>,
) -> Result<()> {
    let config = WebSocketConfig::default()
        .max_message_size(Some(65536))
        .max_frame_size(Some(65536));
    let (mut ws, response) = timeout(GATHER, async {
        if !public_only && library.is_none() {
            return Ok::<_, anyhow::Error>(
                connect_async_with_config(url.as_str(), Some(config), true).await?,
            );
        }
        let host = url
            .host_str()
            .context("missing tracker host")?
            .trim_matches(['[', ']']);
        let port = url
            .port_or_known_default()
            .context("missing tracker port")?;
        let addresses: Vec<_> = tokio::net::lookup_host((host, port))
            .await?
            .filter(|a| !public_only || ports::external(a.ip()))
            .filter(|a| {
                library.as_ref().is_none_or(|l| {
                    (l.bind.is_ipv6() && l.bind.is_unspecified()) || a.is_ipv4() == l.bind.is_ipv4()
                })
            })
            .collect();
        let stream = if let Some(l) = &library
            && !l.bind.is_unspecified()
        {
            let mut last = None;
            for addr in addresses {
                let socket = if addr.is_ipv4() {
                    tokio::net::TcpSocket::new_v4()?
                } else {
                    tokio::net::TcpSocket::new_v6()?
                };
                socket.bind((l.bind, 0).into())?;
                last = Some(socket.connect(addr).await);
                if matches!(last, Some(Ok(_))) {
                    break;
                }
            }
            last.context("no compatible tracker address")??
        } else {
            tokio::net::TcpStream::connect(addresses.as_slice()).await?
        };
        stream.set_nodelay(true)?;
        Ok(tokio_tungstenite::client_async_tls_with_config(
            url.as_str(),
            stream,
            Some(config),
            None,
        )
        .await?)
    })
    .await
    .context(api::TrackerFailure::Timeout)??;

    let local = ws.get_ref().get_ref().local_addr()?.ip().to_canonical();
    let host = match local {
        std::net::IpAddr::V4(ip) if !ip.is_loopback() => ip,
        _ => recovery::default_ipv4().unwrap_or(std::net::Ipv4Addr::LOCALHOST),
    };

    let batch = if let Some(library) = &library
        && response
            .headers()
            .get("x-ztorrent-session")
            .is_some_and(|v| v == "1")
    {
        let hello = json!({"action":"hello","version":1,"peer_id":binary(&id.0),"port":library.port,"tcp":library.tcp,"utp":library.utp,"streaming":true,"upload_bps":library.upload,"connections":library.connections()});
        timeout(GATHER, ws.send(Message::text(hello.to_string()))).await??;
        let reply = timeout(Duration::from_secs(4), ws.next())
            .await?
            .context("no session response")??;
        let ready: Value = serde_json::from_slice(&reply.into_data())?;
        ensure!(
            ready["action"] == "ready" && ready["version"] == 1,
            "unsupported session"
        );
        true
    } else {
        false
    };
    let mut additions = Vec::<(Id20, Ready)>::new();
    let mut pending = std::collections::VecDeque::new();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
    let mut pong = Instant::now();
    let mut flush = tokio::time::interval(Duration::from_millis(20));
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut routes = HashMap::<Id20, mpsc::Sender<Value>>::new();
    let mut cleanup = tokio::time::interval(Duration::from_secs(1));
    loop {
        let msg = tokio::select! {
            _ = heartbeat.tick(), if batch => {
                ensure!(pong.elapsed() < Duration::from_secs(75), "missing heartbeat");
                let load = library.as_ref().unwrap().connections().to_be_bytes();
                timeout(GATHER, ws.send(Message::Ping(load.to_vec().into()))).await??;
                continue;
            }
            _ = flush.tick(), if !additions.is_empty() => {
                let mut bytes = Vec::with_capacity(1 + additions.len() * 20);
                bytes.push(1);
                let mut acks = Vec::with_capacity(additions.len());
                for (id, ready) in additions.drain(..) {
                    if !ready.is_closed() {
                        bytes.extend(id.0);
                        acks.push(ready);
                    }
                }
                if !acks.is_empty() {
                    timeout(GATHER, ws.send(Message::Binary(bytes.into()))).await??;
                    pending.push_back((Instant::now(), acks));
                }
                continue;
            }
            command = commands.recv(), if additions.len() < 2048 && pending.len() < 8 => match command {
                None => return Ok(()),
                Some(Command::Join(hash, tx, ready)) => {
                    if batch {
                        additions.push((hash, ready));
                        routes.insert(hash, tx);
                    } else if ready.send((host, false)).is_ok() {
                        routes.insert(hash, tx);
                    }
                    continue;
                }
                Some(Command::Send(msg)) => msg,
            },
            _ = cleanup.tick() => {
                if let Some((start, _)) = pending.front() {
                    ensure!(start.elapsed() < GATHER, "session ack timeout");
                }
                let closed: Vec<_> = routes.iter().filter(|(_, tx)| tx.is_closed()).map(|(h, _)| *h).collect();
                for hash in &closed {
                    routes.remove(hash);
                }
                if batch {
                    for chunk in closed.chunks(2048) {
                        let mut bytes = vec![2];
                        for hash in chunk {
                            bytes.extend(hash.0);
                        }
                        timeout(GATHER, ws.send(Message::Binary(bytes.into()))).await??;
                    }
                } else {
                    for hash in closed {
                        let stop = json!({"action":"announce","peer_id":binary(&id.0),"info_hash":binary(&hash.0),"event":"stopped","numwant":0,"left":0});
                        timeout(GATHER, ws.send(Message::text(stop.to_string()))).await??;
                    }
                }
                continue;
            }
            frame = ws.next() => {
                let frame = frame.context("tracker closed")??;
                let value = match frame {
                    Message::Text(_) | Message::Binary(_) => serde_json::from_slice::<Value>(&frame.into_data())?,
                    Message::Pong(_) => { pong = Instant::now(); continue; }
                    Message::Close(_) => return Ok(()),
                    _ => continue,
                };
                if batch && value["action"] == "ack" {
                    if value["op"] == 1 {
                        let (_, acks) = pending.pop_front().context("unexpected ack")?;
                        ensure!(value["count"] == acks.len(), "incomplete registration");
                        let mut failed = value["failed"].as_array().into_iter().flatten().peekable();
                        for (i, ready) in acks.into_iter().enumerate() {
                            if failed.next_if(|index| **index == i).is_none() {
                                let _ = ready.send((host, true));
                            }
                        }
                    }
                    continue;
                }
                if let Some(tx) = decode_id(&value["info_hash"]).and_then(|h| routes.get(&h)) {
                    let _ = tx.try_send(value);
                } else if value["info_hash"].is_null() && !value["failure reason"].is_null() {
                    for tx in routes.values() {
                        let _ = tx.try_send(json!({"failure reason": "session rejected"}));
                    }
                    return Ok(());
                }
                continue;
            }
        };
        timeout(GATHER, ws.send(Message::text(msg.to_string()))).await??;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_combine_public_tracker_pair() {
        let ws = Url::parse("wss://tracker.example/").unwrap();
        let http = "https://tracker.example/announce";
        let accepts = |url: &str| paired(&ws, &[ws.to_string(), url.to_owned()]);
        assert!(accepts(http));
        assert!(!accepts("http://tracker.example/announce"));
        assert!(!accepts("https://tracker.example/announce?passkey=abc"));
        assert!(!accepts("https://other.example/announce"));
        assert!(!paired(
            &ws,
            &[
                ws.to_string(),
                http.into(),
                "udp://tracker.example:8080".into()
            ]
        ));
    }

    #[tokio::test]
    async fn unanswered_download_offer_gets_one_early_retry() -> Result<()> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let root = std::env::temp_dir().join(format!("zt-offer-{:032x}", rand::random::<u128>()));
        let owner = api::Client::builder()
            .download_dir(root.join("owner"))
            .dht(false)
            .trackers(false)
            .build()
            .await?;
        std::fs::write(root.join("owner/sample"), [1; 100])?;
        let seed = owner
            .seed_with(
                "sample",
                Version::V2,
                vec![format!("ws://{}/", listener.local_addr()?)],
            )
            .await?;
        let reader = api::Client::builder()
            .download_dir(root.join("reader"))
            .dht(false)
            .low_latency()
            .rtc_port_range(26000, 26255)
            .rtc_host(std::net::Ipv4Addr::LOCALHOST)
            .build()
            .await?;
        let _download = reader.add(seed.metainfo()?.as_slice()).await?;
        let (socket, _) = timeout(Duration::from_secs(3), listener.accept()).await??;
        let mut ws = tokio_tungstenite::accept_async(socket).await?;
        let mut ids = HashSet::new();
        for _ in 0..2 {
            let frame = timeout(Duration::from_secs(5), ws.next())
                .await?
                .context("closed")??;
            let msg: Value = serde_json::from_slice(&frame.into_data())?;
            let sdp = msg["offers"][0]["offer"]["sdp"]
                .as_str()
                .context("missing SDP")?;
            let port = sdp
                .lines()
                .find(|line| line.starts_with("a=candidate:"))
                .and_then(|line| line.split_ascii_whitespace().nth(5))
                .context("missing port")?
                .parse::<u16>()?;
            assert!((26000..=26255).contains(&port));
            assert!(ids.insert(decode_id(&msg["offers"][0]["offer_id"]).context("missing offer")?));
        }
        assert!(timeout(Duration::from_secs(4), ws.next()).await.is_err());
        reader.shutdown().await?;
        owner.shutdown().await?;
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn fallback_respects_playback_and_download_caps() {
        assert!(behind_target(300_000, None, None));
        assert!(!behind_target(900_000, None, None));
        assert!(!behind_target(300_000, None, NonZeroU32::new(100_000)));
        assert!(behind_target(900_000, Some(500_000), None));
        assert!(!behind_target(300_000, Some(80_000), None));
    }

    #[test]
    fn tracker_ids_are_exactly_twenty_octets() {
        let bytes = [0xff; 20];
        assert_eq!(decode_id(&json!(binary(&bytes))), Some(Id20::new(bytes)));
        for bad in ["x".repeat(19), "x".repeat(21), "🦀".repeat(20)] {
            assert!(decode_id(&json!(bad)).is_none());
        }
    }
}
