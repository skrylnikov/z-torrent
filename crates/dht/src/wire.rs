use super::*;
pub fn external(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && !v.is_multicast()
                && v.octets()[0] != 0
                && v.octets()[0] < 240
                && !(v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
        }
        IpAddr::V6(v) => v.segments()[0] & 0xe000 == 0x2000 && v.segments()[..2] != [0x2001, 0xdb8],
    }
}

pub(super) fn endpoint(bytes: &[u8], local: bool) -> Option<SocketAddr> {
    let (ip, &[hi, lo]) = bytes.split_last_chunk::<2>()?;
    let port = u16::from_be_bytes([hi, lo]);
    let addr = match ip.len() {
        4 => SocketAddr::from((<[u8; 4]>::try_from(ip).ok()?, port)),
        16 => SocketAddr::from((<[u8; 16]>::try_from(ip).ok()?, port)),
        _ => return None,
    };
    let addr = SocketAddr::new(addr.ip().to_canonical(), port);
    allowed(addr, local).then_some(addr)
}

pub(super) fn compact(addr: SocketAddr, out: &mut Vec<u8>) {
    match addr.ip() {
        IpAddr::V4(ip) => out.extend(ip.octets()),
        IpAddr::V6(ip) => out.extend(ip.octets()),
    }
    out.extend(addr.port().to_be_bytes())
}

pub(super) fn bytes(out: &mut Vec<u8>, v: &[u8]) {
    out.extend(format!("{}:", v.len()).as_bytes());
    out.extend(v)
}

pub(super) fn id(dict: &[u8], key: &[u8]) -> Option<Id20> {
    Some(Id20::new(blob(dict, key)?.try_into().ok()?))
}

pub(super) fn strings<'a>(dict: &'a [u8], key: &[u8]) -> impl Iterator<Item = &'a [u8]> {
    let mut list = field(dict, key)
        .and_then(|v| v.strip_prefix(b"l"))
        .unwrap_or_default();
    std::iter::from_fn(move || string(&mut list))
}

pub(super) enum Query<'a> {
    Read(Id20, Option<u64>),
    Put(&'a item::Item, Option<u64>, &'a [u8]),
    Find(Id20),
    Sample(Id20),
    Get(Id20, bool, bool),
    Announce(Id20, u16, &'a [u8], bool),
    Ping,
}

impl Query<'_> {
    pub fn packet(&self, d: &Dht, addr: SocketAddr, tid: &[u8], channel: Option<Id20>) -> Vec<u8> {
        let mut out = b"d1:ad".to_vec();
        if let Self::Put(_, Some(cas), _) = self {
            out.extend(format!("3:casi{cas}e").as_bytes());
        }
        out.extend(b"2:id20:");
        out.extend(d.node_id(addr).0);
        let name: &[u8] = match self {
            Self::Ping => b"ping",
            Self::Put(item, _, token) => {
                item.fields(&mut out, true, None);
                out.extend(b"5:token");
                bytes(&mut out, token);
                out.extend(b"1:v");
                out.extend(item.value());
                b"put"
            }
            Self::Read(target, _) | Self::Find(target) | Self::Sample(target) => {
                if let Self::Read(_, Some(seq)) = self {
                    out.extend(format!("3:seqi{seq}e").as_bytes());
                }
                out.extend(b"6:target20:");
                out.extend(target.0);
                if matches!(self, Self::Read(..)) {
                    b"get"
                } else if matches!(self, Self::Sample(_)) {
                    b"sample_infohashes"
                } else {
                    b"find_node"
                }
            }
            Self::Get(hash, noseed, scrape) => {
                out.extend(b"9:info_hash20:");
                out.extend(hash.0);
                if *noseed {
                    out.extend(b"6:noseedi1e")
                }
                if *scrape {
                    out.extend(b"6:scrapei1e")
                }
                b"get_peers"
            }
            Self::Announce(hash, port, token, seed) => {
                out.extend(b"9:info_hash20:");
                out.extend(hash.0);
                out.extend(format!("4:porti{port}e").as_bytes());
                if *seed {
                    out.extend(b"4:seedi1e")
                }
                out.extend(b"5:token");
                bytes(&mut out, token);
                b"announce_peer"
            }
        };
        if d.socket.is_dualstack()
            && matches!(
                self,
                Self::Read(..) | Self::Find(_) | Self::Sample(_) | Self::Get(..)
            )
        {
            out.extend(b"4:wantl2:n42:n6e")
        }
        out.push(b'e');
        if let Some(topic) = channel {
            out.extend(b"1:c20:");
            out.extend(topic.0);
        }
        out.extend(b"1:q");
        bytes(&mut out, name);
        if d.read_only {
            out.extend(b"2:roi1e")
        }
        out.extend(b"1:t");
        bytes(&mut out, tid);
        out.extend(b"1:y1:qe");
        out
    }
}

struct Token {
    ip: IpAddr,
    hash: Id20,
    token: [u8; 16],
    issued: Instant,
    item: bool,
}

#[derive(Default)]
pub(super) struct Server {
    tokens: std::collections::VecDeque<Token>,
    items: item::Store,
    sources: HashMap<IpAddr, u8>,
    count: usize,
    since: Option<Instant>,
}

impl Server {
    pub fn reply(&mut self, d: &Dht, from: SocketAddr, msg: &[u8]) -> Option<Vec<u8>> {
        if self.since.is_none_or(|t| t.elapsed().as_secs() >= 1) {
            self.since = Some(Instant::now());
            self.sources.clear();
            self.count = 0;
        }
        if self.count >= 128 || !allowed(from, d.local) {
            return None;
        }
        self.count += 1;
        let count = self.sources.entry(from.ip()).or_default();
        if *count >= 16 {
            return None;
        }
        *count += 1;
        let tid = blob(msg, b"t")?;
        if tid.len() > 64 {
            return None;
        }
        let a = field(msg, b"a")?;
        let remote = id(a, b"id")?;
        let own = d.node_id(from);
        if remote == own {
            return None;
        }
        let q = blob(msg, b"q")?;
        if let Some(channel) = topic::channel(msg)? {
            let topic = d.topics.lock().get(&channel)?.upgrade()?;
            return topic.reply(from, tid, own, remote, q, a);
        }
        let mut out = b"d2:ip".to_vec();
        observed(&mut out, from);
        out.extend(b"1:rd");
        let mut state = d.state.lock();
        let scrape = q == b"get_peers" && int(a, b"scrape") == Some(1);
        let peers = if q == b"get_peers" {
            state.peers.get(&id(a, b"info_hash")?.as_string())
        } else {
            None
        };
        if scrape && let Some(peers) = peers {
            let mut filters = scrape::Filters::default();
            for peer in peers {
                let bf = if peer.seed {
                    &mut filters.seeds
                } else {
                    &mut filters.peers
                };
                bf.add(peer.addr.ip());
            }
            out.extend(b"4:BFpe256:");
            out.extend(filters.peers.0);
            out.extend(b"4:BFsd256:");
            out.extend(filters.seeds.0);
        }
        out.extend(b"2:id20:");
        out.extend(own.0);
        while self
            .tokens
            .front()
            .is_some_and(|t| t.issued.elapsed().as_secs() >= 600)
        {
            self.tokens.pop_front();
        }
        match q {
            b"ping" => (),
            b"put" => {
                let token = blob(a, b"token")?;
                let Some(issued) = self
                    .tokens
                    .iter()
                    .rev()
                    .find(|t| t.item && t.token == token && t.ip == from.ip())
                else {
                    return Some(error(from, tid, b"203e9:Bad token"));
                };
                let salt = match field(a, b"salt") {
                    Some(mut s) => string(&mut s)?,
                    None => &[],
                };
                let cas = match field(a, b"cas") {
                    Some(_) => Some(int(a, b"cas")? as u64),
                    None => None,
                };
                let stored = item::Item::decode(a, salt).and_then(|item| {
                    if issued.hash.0 != item.target() {
                        return Err(203);
                    }
                    self.items.put(item, cas)
                });
                if let Err(code) = stored {
                    return Some(error(
                        from,
                        tid,
                        format!("{code}e12:Put rejected").as_bytes(),
                    ));
                }
            }
            b"get" | b"find_node" | b"get_peers" | b"sample_infohashes" => {
                let get = q == b"get_peers";
                let target = id(a, if get { b"info_hash" } else { b"target" })?;
                let sample = q == b"sample_infohashes";
                if sample {
                    out.extend(format!("8:intervali{}e", state.sample_interval()).as_bytes());
                }
                let stored = if q == b"get" {
                    self.items.get(&target)
                } else {
                    None
                };
                let known = int(a, b"seq");
                let send = stored.filter(|item| {
                    !item
                        .signature()
                        .is_some_and(|s| known.is_some_and(|n| n as u64 >= s.seq))
                });
                if let Some(auth) = send.and_then(item::Item::signature) {
                    out.extend(b"1:k32:");
                    out.extend(auth.key);
                }
                let want = field(a, b"want").is_some();
                let mut values = Vec::new();
                if let Some(peers) = peers {
                    let mut matching: Vec<_> = peers
                        .iter()
                        .filter(|p| p.addr.is_ipv4() == from.is_ipv4())
                        .collect();
                    if int(a, b"noseed") == Some(1) {
                        matching.sort_by_key(|p| p.seed)
                    }
                    for p in matching.into_iter().take(if scrape { 24 } else { 32 }) {
                        values.extend(if from.is_ipv4() {
                            b"6:".as_slice()
                        } else {
                            b"18:"
                        });
                        compact(p.addr, &mut values);
                    }
                }
                if values.is_empty() {
                    for (i, key, flag) in [
                        (0, b"5:nodes".as_slice(), b"n4"),
                        (1, b"6:nodes6".as_slice(), b"n6"),
                    ] {
                        let requested = if want {
                            strings(a, b"want").any(|x| x == flag)
                        } else {
                            (i == 1) == from.is_ipv6()
                        };
                        if !requested {
                            continue;
                        }
                        let mut nodes = Vec::new();
                        for (node, addr) in state.tables[i].closest(target, true) {
                            if let Some(item) = send
                                && out.len() + nodes.len() + item.value().len() + 260 > 1232
                            {
                                break;
                            }
                            if node != remote {
                                nodes.extend(node.0);
                                compact(addr, &mut nodes)
                            }
                        }
                        out.extend(key);
                        bytes(&mut out, &nodes);
                    }
                }
                if sample {
                    out.extend(format!("3:numi{}e7:samples", state.peers.len()).as_bytes());
                    bytes(&mut out, state.sample_bytes());
                }
                if let Some(item) = stored {
                    item.fields(&mut out, false, known)
                }
                if get || q == b"get" {
                    let token = rand::random();
                    if self.tokens.len() == 4096 {
                        self.tokens.pop_front();
                    }
                    self.tokens.push_back(Token {
                        ip: from.ip(),
                        hash: target,
                        token,
                        issued: Instant::now(),
                        item: q == b"get",
                    });
                    out.extend(b"5:token16:");
                    out.extend(token);
                }
                if let Some(item) = send {
                    out.extend(b"1:v");
                    out.extend(item.value());
                }
                if !values.is_empty() {
                    out.extend(b"6:valuesl");
                    out.extend(values);
                    out.push(b'e')
                }
            }
            b"announce_peer" => {
                let hash = id(a, b"info_hash")?;
                let token = blob(a, b"token")?;
                let port = if int(a, b"implied_port").unwrap_or(0) != 0 {
                    from.port()
                } else {
                    u16::try_from(int(a, b"port")?).ok()?
                };
                if port == 0
                    || !self
                        .tokens
                        .iter()
                        .rev()
                        .any(|t| !t.item && t.token == token && t.ip == from.ip() && t.hash == hash)
                {
                    return Some(error(from, tid, b"203e9:Bad token"));
                }
                state.announce(
                    hash,
                    SocketAddr::new(from.ip(), port),
                    int(a, b"seed") == Some(1),
                );
            }
            _ => return Some(error(from, tid, b"204e14:Method Unknown")),
        }
        out.extend(b"e1:t");
        bytes(&mut out, tid);
        out.extend(b"1:y1:re");
        Some(out)
    }
}

fn observed(out: &mut Vec<u8>, from: SocketAddr) {
    out.extend(if from.is_ipv4() {
        b"6:".as_slice()
    } else {
        b"18:"
    });
    compact(from, out);
}

fn error(from: SocketAddr, tid: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = b"d1:eli".to_vec();
    out.extend(body);
    out.extend(b"e2:ip");
    observed(&mut out, from);
    out.extend(b"1:t");
    bytes(&mut out, tid);
    out.extend(b"1:y1:ee");
    out
}
