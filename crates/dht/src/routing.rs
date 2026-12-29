use super::*;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

const K: usize = 8;

#[derive(Clone, Deserialize, Serialize)]
struct Contact {
    #[serde(serialize_with = "hex")]
    id: Id20,
    addr: SocketAddr,
    #[serde(skip)]
    seen: Option<Instant>,
    #[serde(skip)]
    failures: u8,
}

fn hex<S: serde::Serializer>(id: &Id20, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&id.as_string())
}

#[derive(Clone, Deserialize, Serialize)]
enum Data {
    Leaf { nodes: Vec<Contact> },
    LeftRight(usize, usize),
}

#[derive(Clone, Deserialize, Serialize)]
struct Bucket {
    bits: u8,
    #[serde(serialize_with = "hex")]
    start: Id20,
    #[serde(serialize_with = "hex")]
    end_inclusive: Id20,
    data: Data,
}

#[derive(Clone, Serialize)]
pub(super) struct Table {
    #[serde(serialize_with = "hex")]
    pub id: Id20,
    pub size: usize,
    buckets: Buckets,
}

#[derive(Clone, Serialize)]
struct Buckets {
    data: Vec<Bucket>,
    size: usize,
    max_size: usize,
}

impl Table {
    pub fn rebind(&mut self, ip: IpAddr) {
        let id = identity::bind(self.id, ip);
        if id == self.id {
            return;
        }
        let old = std::mem::replace(self, Self::new(id));
        for n in old.contacts().filter(|n| n.failures < 2) {
            self.insert(n.id, n.addr, n.seen)
        }
    }

    pub fn known(&self, addr: SocketAddr) -> bool {
        self.contacts().any(|n| n.addr == addr && n.seen.is_some())
    }
    fn new(id: Id20) -> Self {
        let root = Bucket {
            bits: 160,
            start: Id20::new([0; 20]),
            end_inclusive: Id20::new([255; 20]),
            data: Data::Leaf { nodes: vec![] },
        };
        Self {
            id,
            size: 0,
            buckets: Buckets {
                data: vec![root],
                size: 0,
                max_size: 512,
            },
        }
    }

    fn contacts(&self) -> impl Iterator<Item = &Contact> {
        self.buckets.data.iter().flat_map(|b| match &b.data {
            Data::Leaf { nodes } => nodes.as_slice(),
            _ => &[],
        })
    }

    pub fn closest(&self, target: Id20, verified: bool) -> Vec<(Id20, SocketAddr)> {
        let mut nodes: Vec<_> = self
            .contacts()
            .filter(|n| {
                n.failures < 2
                    && (!verified
                        || identity::valid(n.id, n.addr.ip())
                            && n.seen.is_some_and(|t| t.elapsed().as_secs() < 900))
            })
            .map(|n| (n.id, n.addr))
            .collect();
        nodes.sort_unstable_by_key(|n| (!identity::valid(n.0, n.1.ip()), distance(n.0, target)));
        nodes.truncate(K);
        nodes
    }

    pub fn failed(&mut self, addr: SocketAddr) {
        for b in &mut self.buckets.data {
            if let Data::Leaf { nodes } = &mut b.data
                && let Some(n) = nodes.iter_mut().find(|n| n.addr == addr)
            {
                n.failures = n.failures.saturating_add(1);
                break;
            }
        }
    }

    pub fn insert(&mut self, id: Id20, addr: SocketAddr, seen: Option<Instant>) {
        if id == self.id
            || self
                .contacts()
                .any(|n| n.addr == addr && n.id != id && n.failures < 2)
        {
            return;
        }
        let entry = Contact {
            id,
            addr,
            seen,
            failures: 0,
        };
        let tree = &mut self.buckets.data;
        let mut i = 0;
        loop {
            let b = &mut tree[i];
            let nodes = match &mut b.data {
                Data::LeftRight(l, r) => {
                    let (l, r) = (*l, *r);
                    i = if id <= tree[l].end_inclusive { l } else { r };
                    continue;
                }
                Data::Leaf { nodes } => nodes,
            };
            if let Some(n) = nodes.iter_mut().find(|n| n.id == id) {
                if n.addr == addr || n.failures >= 2 || n.seen.is_none() {
                    *n = entry
                }
                return;
            }
            if let Some(n) = nodes
                .iter_mut()
                .find(|n| n.failures >= 2 || n.seen.is_some_and(|t| t.elapsed().as_secs() > 1800))
            {
                *n = entry;
                return;
            }
            if self.size >= self.buckets.max_size {
                return;
            }
            if nodes.len() < K {
                nodes.push(entry);
                self.size += 1;
                self.buckets.size = self.size;
                return;
            }
            if b.bits == 0 || !(b.start..=b.end_inclusive).contains(&self.id) {
                return;
            }
            let bits = b.bits - 1;
            let byte = 19 - usize::from(bits / 8);
            let mask = 1 << (bits % 8);
            let mut middle = b.start;
            middle.0[byte] |= mask;
            let mut left_end = b.end_inclusive;
            left_end.0[byte] &= !mask;
            let (left, right) = std::mem::take(nodes)
                .into_iter()
                .partition(|n| n.id < middle);
            let (start, end_inclusive) = (b.start, b.end_inclusive);
            let l = tree.len();
            tree[i].data = Data::LeftRight(l, l + 1);
            tree.push(Bucket {
                bits,
                start,
                end_inclusive: left_end,
                data: Data::Leaf { nodes: left },
            });
            tree.push(Bucket {
                bits,
                start: middle,
                end_inclusive,
                data: Data::Leaf { nodes: right },
            });
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Peer {
    pub addr: SocketAddr,
    #[serde(default)]
    pub seed: bool,
    time: DateTime<Utc>,
}

#[derive(Clone)]
pub(super) struct State {
    pub tables: [Table; 2],
    pub peers: HashMap<String, Vec<Peer>>,
    pub sample: (Option<Instant>, Vec<u8>),
}

impl State {
    pub fn new(id: Id20) -> Self {
        Self {
            tables: [Table::new(id), Table::new(id)],
            peers: HashMap::new(),
            sample: Default::default(),
        }
    }
    pub fn table(&mut self, addr: SocketAddr) -> &mut Table {
        &mut self.tables[usize::from(addr.is_ipv6())]
    }
    pub fn expire(&mut self) {
        let now = Utc::now();
        let count = self.peers.len();
        self.peers.retain(|_, peers| {
            peers.retain(|p| (0..1800).contains(&(now - p.time).num_seconds()));
            !peers.is_empty()
        });
        if count != self.peers.len() {
            self.sample.0 = None;
        }
    }
    pub fn announce(&mut self, hash: Id20, addr: SocketAddr, seed: bool) {
        let full = self.peers.values().map(Vec::len).sum::<usize>() >= 1000;
        let key = hash.as_string();
        if let Some(peer) = self
            .peers
            .get_mut(&key)
            .and_then(|v| v.iter_mut().find(|p| p.addr.ip() == addr.ip()))
        {
            peer.addr = addr;
            peer.seed = seed;
            peer.time = Utc::now();
        } else if !full {
            let peers = self.peers.entry(key).or_default();
            if peers.len() < 64 {
                peers.push(Peer {
                    seed,
                    addr,
                    time: Utc::now(),
                })
            }
        }
    }

    // Rebuild from leaf contacts. Never follow indices from an untrusted snapshot.
    pub fn restore(value: Value, local: bool) -> Option<(Self, u16)> {
        let id = value["table"]["id"].as_str()?.parse().ok()?;
        let port = value["addr"].as_str()?.parse::<SocketAddr>().ok()?.port();
        let mut state = Self::new(id);
        for (i, key) in ["table", "table_v6"].iter().enumerate() {
            if let Some(saved) = value[key]["id"].as_str().and_then(|v| v.parse().ok()) {
                state.tables[i].id = saved;
            }
            if let Some(buckets) = value[key]["buckets"]["data"].as_array() {
                for b in buckets.iter().take(321) {
                    if let Ok(Data::Leaf { nodes }) = serde_json::from_value(b["data"].clone()) {
                        for n in nodes.into_iter().take(K) {
                            if n.addr.is_ipv6() == (i == 1) && allowed(n.addr, local) {
                                state.tables[i].insert(n.id, n.addr, None)
                            }
                        }
                    }
                }
            }
        }
        if let Ok(peers) = serde_json::from_value::<HashMap<String, Vec<Peer>>>(
            value["peer_store"]["peers"].clone(),
        ) {
            let mut remaining = 1000;
            for (hash, mut v) in peers {
                if hash.parse::<Id20>().is_err() {
                    continue;
                }
                v.retain(|p| allowed(p.addr, local));
                v.sort_by_key(|p| std::cmp::Reverse(p.time));
                let mut ips = HashSet::new();
                v.retain(|p| ips.insert(p.addr.ip()));
                v.truncate(remaining.min(64));
                remaining -= v.len();
                state.peers.insert(hash, v);
                if remaining == 0 {
                    break;
                }
            }
        }
        state.expire();
        Some((state, port))
    }

    pub fn snapshot(&self, addr: SocketAddr) -> Value {
        json!({"addr":addr,"table":self.tables[0],"table_v6":self.tables[1],
        "peer_store":{"self_id":self.tables[0].id.as_string(),"tokens":[],"max_remembered_tokens":1000,
        "max_remembered_peers":1000,"max_distance":"00000fffffffffffffffffffffffffffffffffff",
        "peers":self.peers,"peers_len":self.peers.values().map(Vec::len).sum::<usize>()}})
    }
}
