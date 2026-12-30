use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, hash_map::RandomState},
    hash::BuildHasher,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

pub type Id = [u8; 20];
pub type Result<T> = std::result::Result<T, &'static str>;
pub const MAX_QUERY: usize = 256;
const SHARDS: usize = 32;
const TTL: Duration = Duration::from_secs(1200);
pub const INTERVAL: u32 = 600;

pub fn binary(id: Id) -> String {
    id.into_iter().map(char::from).collect()
}

pub struct Session {
    pub opened: Instant,
    pub tx: mpsc::Sender<Value>,
    pub batch: bool,
    pub port: u16,
    pub capacity: u32,
    pub connections: AtomicU32,
    pub streaming: bool,
    pub tcp: bool,
    pub utp: bool,
}

#[derive(Clone)]
pub struct Peer {
    pub id: Id,
    pub addr: SocketAddr,
    pub seed: bool,
    pub partial: bool,
    pub session: Option<Arc<Session>>,
    pub seen: Instant,
}

impl Peer {
    pub fn ip(&self) -> bool {
        self.session
            .as_ref()
            .is_none_or(|s| s.batch && (s.tcp || s.utp))
    }
    pub fn owned_by(&self, owner: &Arc<Session>) -> bool {
        self.session.as_ref().is_some_and(|s| Arc::ptr_eq(s, owner))
    }
    fn live(&self) -> bool {
        (self.session.as_ref().is_some_and(|s| s.batch) || self.seen.elapsed() < TTL)
            && self.session.as_ref().is_none_or(|s| !s.tx.is_closed())
    }
    fn score(&self) -> (bool, bool, u32, std::cmp::Reverse<u32>) {
        let session = self.session.as_ref();
        let load = session.map_or(0, |s| s.connections.load(Relaxed));
        (
            self.seed,
            session.is_some_and(|s| s.streaming),
            session.map_or(0, |s| s.capacity / load.saturating_add(1)),
            std::cmp::Reverse(load),
        )
    }
}

#[derive(Default, Serialize, Debug)]
pub struct Stats {
    pub complete: u32,
    pub downloaded: u32,
    pub downloaders: u32,
    pub incomplete: u32,
    #[serde(skip)]
    pub webrtc: u32,
}

#[derive(Default)]
struct Swarm {
    peers: Vec<Peer>,
    downloaded: u32,
    last_completion: Option<Instant>,
}

impl Swarm {
    fn stats(&self) -> Stats {
        let mut stats = Stats {
            downloaded: self.downloaded,
            ..Default::default()
        };
        for peer in &self.peers {
            if peer.seed {
                stats.complete += 1;
                stats.webrtc += u32::from(peer.session.is_some());
            } else {
                stats.incomplete += 1;
                stats.downloaders += u32::from(!peer.partial);
            }
        }
        stats
    }
    fn retain(&self) -> bool {
        !self.peers.is_empty() || self.last_completion.is_some_and(|t| t.elapsed() < TTL)
    }
}

#[derive(Default)]
struct Shard {
    swarms: HashMap<Id, Swarm>,
    members: usize,
}

#[derive(Default)]
pub struct Registry {
    shards: [Mutex<Shard>; SHARDS],
    hash: RandomState,
    pub announces: AtomicUsize,
    pub demands: AtomicUsize,
    pub dropped: AtomicUsize,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Transport {
    Http,
    Udp,
    Ws,
}

impl Registry {
    fn shard(&self, id: &Id) -> &Mutex<Shard> {
        &self.shards[self.hash.hash_one(id) as usize % SHARDS]
    }

    fn edit<T>(
        &self,
        id: Id,
        create: bool,
        op: impl FnOnce(&mut Swarm, bool) -> Result<T>,
    ) -> Result<T> {
        let mut shard = self.shard(&id).lock();
        let Shard { swarms, members } = &mut *shard;
        if !swarms.contains_key(&id) {
            if !create {
                return op(&mut Swarm::default(), false);
            }
            if swarms.len() >= 65536 {
                return Err("swarm capacity reached");
            }
        }
        let swarm = swarms.entry(id).or_default();
        let before = swarm.peers.len();
        swarm.peers.retain(Peer::live);
        let room = *members - before + swarm.peers.len() < 200_000;
        let result = op(swarm, room);
        *members = *members - before + swarm.peers.len();
        if !swarm.retain() {
            swarms.remove(&id);
        }
        result
    }

    pub fn stats(&self, id: Id) -> Stats {
        self.edit(id, false, |s, _| Ok(s.stats())).unwrap()
    }

    pub fn remove(&self, id: Id, owner: &Arc<Session>) {
        let _ = self.edit(id, false, |s, _| {
            s.peers.retain(|p| !p.owned_by(owner));
            Ok(())
        });
    }

    pub fn announce(
        &self,
        hash: Id,
        peer: Peer,
        event: &str,
        want: usize,
        transport: Transport,
    ) -> Result<(Stats, Vec<Peer>)> {
        if !matches!(
            event,
            "" | "started" | "update" | "completed" | "paused" | "stopped"
        ) {
            return Err("invalid event");
        }
        self.announces.fetch_add(1, Relaxed);
        self.edit(hash, event != "stopped", |s, room| {
            // A reconnect can overlap the HTTP fallback for this same listening endpoint.
            if peer.session.as_ref().is_some_and(|ws| ws.batch) {
                s.peers
                    .retain(|p| p.session.is_some() || p.addr != peer.addr || p.id != peer.id);
            } else if peer.session.is_none()
                && s.peers.iter().any(|p| {
                    p.addr == peer.addr
                        && p.id == peer.id
                        && p.session.as_ref().is_some_and(|ws| ws.batch)
                })
            {
                return Ok((s.stats(), vec![]));
            }
            let index = s
                .peers
                .iter()
                .position(|p| match (&peer.session, &p.session) {
                    (Some(_), Some(_)) => p.id == peer.id,
                    (None, None) => p.addr == peer.addr,
                    _ => false,
                });
            if event == "stopped" {
                if let Some(i) = index
                    && peer
                        .session
                        .as_ref()
                        .is_none_or(|ws| s.peers[i].owned_by(ws))
                {
                    s.peers.swap_remove(i);
                }
                return Ok((s.stats(), vec![]));
            }
            if let Some(i) = index
                && let (Some(new), Some(current)) = (&peer.session, &s.peers[i].session)
                && new.opened < current.opened
            {
                return Err("session superseded");
            }
            if index.is_none() && !room {
                return Err("tracker capacity reached");
            }
            if index.is_none() && s.peers.len() >= 1000 {
                return Err("swarm full");
            }
            if peer.seed && index.map_or(event == "completed", |i| !s.peers[i].seed) {
                s.downloaded = s.downloaded.saturating_add(1);
                s.last_completion = Some(Instant::now());
            }
            if let Some(i) = index {
                s.peers[i] = peer.clone()
            } else {
                if s.peers.is_empty() {
                    s.peers.reserve_exact(1);
                }
                s.peers.push(peer.clone())
            }
            let stats = s.stats();
            if want == 0 {
                return Ok((stats, vec![]));
            }
            let mut candidates: Vec<_> = s
                .peers
                .iter()
                .filter(|p| {
                    if p.id == peer.id || (peer.seed && p.seed) {
                        return false;
                    }
                    match transport {
                        Transport::Ws => p.session.is_some(),
                        Transport::Http => p.ip() && p.addr != peer.addr,
                        Transport::Udp => {
                            p.ip() && p.addr != peer.addr && p.addr.is_ipv4() == peer.addr.is_ipv4()
                        }
                    }
                })
                .collect();
            // Randomize equal sources and reserve one position for exploration.
            use rand::seq::SliceRandom;
            candidates.shuffle(&mut rand::rng());
            let explore = if want > 1 && candidates.len() > want {
                candidates.pop()
            } else {
                None
            };
            candidates.sort_by_cached_key(|p| std::cmp::Reverse(p.score()));
            candidates.truncate(want - usize::from(explore.is_some()));
            candidates.extend(explore);
            Ok((stats, candidates.into_iter().cloned().collect()))
        })
    }

    pub fn notify(&self, hash: Id, reader: &Peer, peers: &[Peer]) {
        if reader.seed || reader.partial {
            return;
        }
        for session in peers
            .iter()
            .filter_map(|p| p.session.as_ref())
            .filter(|s| s.batch)
            .take(2)
        {
            self.demands.fetch_add(1, Relaxed);
            let msg =
                json!({"action":"demand","info_hash":binary(hash),"peer":reader.addr.to_string()});
            if session.tx.try_send(msg).is_err() {
                self.dropped.fetch_add(1, Relaxed);
            }
        }
    }

    pub fn relay(&self, hash: Id, owner: &Arc<Session>, to: Id, msg: Value) -> Result<()> {
        self.edit(hash, false, |s, _| {
            if !s.peers.iter().any(|p| p.owned_by(owner)) {
                return Err("not joined");
            }
            let tx = s
                .peers
                .iter()
                .find(|p| p.id == to && p.session.is_some())
                .and_then(|p| p.session.as_ref())
                .ok_or("peer offline")?;
            tx.tx.try_send(msg).map_err(|_| "peer busy")
        })
    }

    pub async fn expire(&self) {
        loop {
            for shard in &self.shards {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let mut shard = shard.lock();
                let mut n = 0;
                shard.swarms.retain(|_, s| {
                    s.peers.retain(Peer::live);
                    n += s.peers.len();
                    s.retain()
                });
                shard.members = n;
            }
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        self.shards.iter().fold((0, 0), |(s, p), shard| {
            let shard = shard.lock();
            (s + shard.swarms.len(), p + shard.members)
        })
    }

    pub fn summary(&self) -> Value {
        let mut peers = HashMap::<Id, u8>::new();
        let mut active = 0;
        let mut clients = HashSet::new();
        for shard in &self.shards {
            for swarm in shard.lock().swarms.values() {
                active += usize::from(!swarm.peers.is_empty());
                for p in &swarm.peers {
                    *peers.entry(p.id).or_default() |=
                        if p.seed { 1 } else { 2 } | if p.addr.is_ipv4() { 4 } else { 8 };
                    if let Some(ws) = &p.session {
                        clients.insert(Arc::as_ptr(ws));
                    }
                }
            }
        }
        let count = |mask: u8, value: u8| peers.values().filter(|&&v| v & mask == value).count();
        let mut families = HashMap::<_, HashMap<_, usize>>::new();
        for id in peers.keys() {
            let name = match &id[..3] {
                b"-ZT" => "Z-Torrent",
                b"-qB" => "qBittorrent",
                b"-TR" => "Transmission",
                b"-WW" => "WebTorrent",
                _ => "Other",
            };
            *families.entry(name).or_default().entry("all").or_default() += 1;
        }
        let (s, m) = self.counts();
        json!({"torrents":s,"activeTorrents":active,"peersAll":peers.len(),"peersSeederOnly":count(3,1),"peersLeecherOnly":count(3,2),"peersSeederAndLeecher":count(3,3),"peersIPv4":count(4,4),"peersIPv6":count(8,8),"memberships":m,"sockets":clients.len(),"clients":families})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(id: u8) -> Peer {
        Peer {
            id: [id; 20],
            addr: ([127, 0, 0, 1], id.into()).into(),
            seed: true,
            partial: false,
            seen: Instant::now(),
            session: None,
        }
    }

    #[test]
    fn expires_idle_peers_and_completion_history() {
        let reg = Registry::default();
        let hash = [0; 20];
        let mut stale = seed(1);
        stale.seen -= TTL;
        reg.announce(hash, stale, "started", 0, Transport::Http)
            .unwrap();
        assert_eq!(reg.stats(hash).complete, 0);
        assert_eq!(reg.counts(), (0, 0));
        reg.announce(hash, seed(1), "completed", 0, Transport::Udp)
            .unwrap();
        reg.announce(hash, seed(1), "stopped", 0, Transport::Udp)
            .unwrap();
        assert_eq!(reg.stats(hash).downloaded, 1);
        reg.edit(hash, false, |s, _| {
            s.last_completion = Some(Instant::now() - TTL);
            Ok(())
        })
        .unwrap();
        assert_eq!(reg.counts(), (0, 0));
    }

    #[test]
    fn capacity_allows_refreshes_and_removals() {
        let reg = Registry::default();
        let hash = [0; 20];
        let add = |id| reg.announce(hash, seed(id), "started", 0, Transport::Http);
        add(1).unwrap();
        reg.shard(&hash).lock().members = 200_000;
        assert!(add(2).is_err());
        add(1).unwrap();
        reg.announce(hash, seed(1), "stopped", 0, Transport::Http)
            .unwrap();
        add(2).unwrap();
    }
}
