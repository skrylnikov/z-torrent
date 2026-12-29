//! BEP 50. Only bootstrap discovery uses the public DHT.
use super::*;
use item::Item;
use tokio::sync::{Notify, watch};

pub(super) fn channel(msg: &[u8]) -> Option<Option<Id20>> {
    let mut topic = None;
    bencode::entries(msg, |key, value| {
        if key == b"c" {
            if topic.is_some() {
                return None;
            }
            let mut raw = value;
            topic = Some(Id20::new(string(&mut raw)?.try_into().ok()?));
        }
        Some(())
    })?;
    Some(topic)
}

#[derive(Default)]
struct Routes {
    contacts: HashMap<SocketAddr, Id20>,
    tokens: std::collections::VecDeque<(IpAddr, [u8; 16], Instant)>,
}
impl Routes {
    fn insert(&mut self, own: Id20, remote: Id20, addr: SocketAddr) {
        if own == remote || !identity::valid(remote, addr.ip()) {
            return;
        }
        self.contacts.insert(addr, remote);
        // Keep eight nodes on each side of the innermost split. More distant buckets have K=1.
        let mut nodes: Vec<_> = self
            .contacts
            .iter()
            .map(|(a, id)| (distance(own, *id), *a))
            .collect();
        nodes.sort_unstable();
        let mut depth = 0;
        while depth < 160 && nodes.iter().take_while(|(d, _)| prefix(d) >= depth).count() > 8 {
            depth += 1;
        }
        let mut sizes = HashMap::new();
        for (d, a) in nodes {
            let bucket = prefix(&d).min(depth);
            let count = sizes.entry(bucket).or_insert(0);
            *count += 1;
            if *count > if bucket + 1 >= depth { 8 } else { 1 } {
                self.contacts.remove(&a);
            }
        }
    }
}
fn prefix(d: &[u8; 20]) -> usize {
    d.iter()
        .position(|v| *v != 0)
        .map_or(160, |n| 8 * n + d[n].leading_zeros() as usize)
}

pub(super) struct Topic {
    target: Id20,
    latest: watch::Sender<Item>,
    routes: Mutex<Routes>,
    forward: Notify,
    candidates: mpsc::Sender<SocketAddr>,
}

impl Topic {
    #[cfg(test)]
    pub(super) fn has_contacts(&self) -> bool {
        !self.routes.lock().contacts.is_empty()
    }
    fn accept(&self, item: Item, cas: Option<u64>) -> Result<(), u16> {
        if item.target() != self.target.0 || item.signature().is_none() {
            return Err(203);
        }
        let mut code = 302;
        if self.latest.send_if_modified(|old| {
            if cas.is_some() && cas != old.seq() {
                code = 301;
                return false;
            }
            if item.seq() <= old.seq() {
                return false;
            }
            *old = item;
            true
        }) {
            self.forward.notify_one();
            Ok(())
        } else {
            Err(code)
        }
    }

    pub(super) fn reply(
        &self,
        from: SocketAddr,
        tid: &[u8],
        own: Id20,
        remote: Id20,
        q: &[u8],
        a: &[u8],
    ) -> Option<Vec<u8>> {
        let mut out = b"d1:c20:".to_vec();
        out.extend(self.target.0);
        let header = out.len();
        out.extend(b"1:rd2:id20:");
        out.extend(own.0);
        match q {
            b"ping" => (),
            b"get" | b"find_node" => {
                let target = id(a, b"target")?;
                let get = q == b"get";
                if get && target != self.target {
                    return None;
                }
                let latest = self.latest.borrow().clone();
                let known = int(a, b"seq");
                let send = get && known.is_none_or(|n| Some(n as u64) < latest.seq());
                if send {
                    out.extend(b"1:k32:");
                    out.extend(latest.signature()?.key);
                }
                let mut routes = self.routes.lock();
                if !routes.contacts.contains_key(&from) && identity::valid(remote, from.ip()) {
                    let _ = self.candidates.try_send(from);
                }
                let mut contacts: Vec<_> = routes
                    .contacts
                    .iter()
                    .filter(|(addr, _)| addr.is_ipv4() == from.is_ipv4() && **addr != from)
                    .collect();
                contacts.sort_unstable_by_key(|(_, node)| distance(**node, target));
                let mut nodes = Vec::new();
                for (addr, node) in contacts.into_iter().take(8) {
                    if send && latest.value().len() + nodes.len() + 288 > 1232 {
                        break;
                    }
                    nodes.extend(node.0);
                    wire::compact(*addr, &mut nodes);
                }
                out.extend(if from.is_ipv4() {
                    b"5:nodes".as_slice()
                } else {
                    b"6:nodes6"
                });
                wire::bytes(&mut out, &nodes);
                if get {
                    latest.fields(&mut out, false, known);
                    let token = rand::random::<[u8; 16]>();
                    if routes.tokens.len() == 256 {
                        routes.tokens.pop_front();
                    }
                    routes.tokens.push_back((from.ip(), token, Instant::now()));
                    out.extend(b"5:token16:");
                    out.extend(token);
                    if send {
                        out.extend(b"1:v");
                        out.extend(latest.value());
                    }
                }
            }
            b"put" => {
                let token = blob(a, b"token")?;
                let valid = self.routes.lock().tokens.iter().rev().any(|(ip, t, time)| {
                    *ip == from.ip() && token == t && time.elapsed().as_secs() < 600
                });
                let result = if !valid {
                    Err(203)
                } else {
                    let cas = match field(a, b"cas") {
                        None => None,
                        Some(_) => Some(int(a, b"cas")? as u64),
                    };
                    let salt = match field(a, b"salt") {
                        Some(_) => blob(a, b"salt")?,
                        None => &[],
                    };
                    Item::decode(a, salt).and_then(|item| self.accept(item, cas))
                };
                if let Err(code) = result {
                    out.truncate(header);
                    out.extend(format!("1:eli{code}e12:Put rejectede").as_bytes());
                    out.extend(b"1:t");
                    wire::bytes(&mut out, tid);
                    out.extend(b"1:y1:ee");
                    return Some(out);
                }
                self.routes.lock().insert(own, remote, from);
            }
            _ => return None,
        }
        out.extend(b"e1:t");
        wire::bytes(&mut out, tid);
        out.extend(b"1:y1:re");
        Some(out)
    }

    async fn sync(&self, d: &Dht, addr: SocketAddr) -> Option<Vec<SocketAddr>> {
        let current = self.latest.borrow().clone();
        let reply = d
            .scoped(
                addr,
                Query::Read(self.target, current.seq()),
                Some(self.target),
            )
            .await?;
        let r = field(&reply, b"r")?;
        let remote = id(r, b"id")?;
        let own = d.node_id(addr);
        if remote == own || !identity::valid(remote, addr.ip()) {
            return None;
        }
        self.routes.lock().insert(own, remote, addr);
        if field(r, b"v").is_some() {
            let item = Item::decode(r, &current.signature()?.salt).ok()?;
            self.accept(item, None).ok()?;
        } else if int(r, b"seq").map(|v| v as u64) < current.seq() {
            let token = blob(r, b"token").filter(|v| !v.is_empty() && v.len() <= 128)?;
            d.scoped(addr, Query::Put(&current, None, token), Some(self.target))
                .await?;
        }
        let mut discovered = Vec::new();
        for (key, width) in [(b"nodes".as_slice(), 26), (b"nodes6".as_slice(), 38)] {
            for node in blob(r, key).unwrap_or_default().chunks_exact(width).take(8) {
                let remote = Id20::new(node[..20].try_into().unwrap());
                if let Some(peer) = endpoint(&node[20..], d.local && addr.ip().is_loopback())
                    && remote != d.node_id(peer)
                    && identity::valid(remote, peer.ip())
                {
                    discovered.push(peer);
                }
            }
        }
        Some(discovered)
    }

    async fn run(&self, d: &Arc<Dht>, mut candidates: mpsc::Receiver<SocketAddr>) {
        let mut peers = d.get_peers(self.target, Some(d.listen_addr().port()));
        let retry = tokio::time::sleep(Duration::from_secs(2));
        tokio::pin!(retry);
        let mut retried = false;
        let mut pending = HashSet::<SocketAddr>::new();
        let mut visited = HashSet::new();
        let mut jobs = FuturesUnordered::new();
        let mut active = HashSet::new();
        let mut refresh = tokio::time::interval(Duration::from_secs(300));
        loop {
            while jobs.len() < 4 {
                let Some(&addr) = pending.iter().find(|&a| !active.contains(a)) else {
                    break;
                };
                pending.remove(&addr);
                active.insert(addr);
                if visited.len() < 64 {
                    visited.insert(addr);
                }
                jobs.push(async move { (addr, self.sync(d, addr).await) });
            }
            tokio::select! {
                _=&mut retry,if !retried=>{
                    retried=true;
                    if self.routes.lock().contacts.is_empty(){
                        peers=d.get_peers(self.target,Some(d.listen_addr().port()));
                    }
                }
                _=self.forward.notified()=>pending.extend(self.routes.lock().contacts.keys().copied()),
                _=refresh.tick()=>{
                    visited.clear();
                    pending.extend(self.routes.lock().contacts.keys().copied());
                }
                Some((addr,result))=jobs.next()=>{
                    active.remove(&addr);
                    if let Some(nodes)=result {
                        for peer in nodes {
                            if visited.len()>=64 { break; }
                            if visited.insert(peer) { pending.insert(peer); }
                        }
                    } else {
                        self.routes.lock().contacts.remove(&addr);
                    }
                }
                Some(addr)=peers.next()=>{pending.insert(addr);},
                Some(addr)=candidates.recv(),if pending.len()<64=>{pending.insert(addr);},
            }
        }
    }
}

impl Dht {
    /// Join a BEP 50 overlay with a verified mutable value. Drop all receivers to leave.
    pub fn subscribe_topic(
        self: &Arc<Self>,
        initial: Item,
    ) -> anyhow::Result<watch::Receiver<Item>> {
        anyhow::ensure!(
            !self.read_only && initial.signature().is_some(),
            "topic requires a writable DHT and signed item"
        );
        let target = Id20::new(initial.target());
        let mut topics = self.topics.lock();
        topics.retain(|_, t| t.strong_count() > 0);
        if let Some(topic) = topics.get(&target).and_then(|t| t.upgrade()) {
            let rx = topic.latest.subscribe();
            let _ = topic.accept(initial, None);
            return Ok(rx);
        }
        anyhow::ensure!(topics.len() < 256, "topic limit reached");
        let (latest, rx) = watch::channel(initial);
        let (candidates, requests) = mpsc::channel(16);
        let topic = Arc::new(Topic {
            target,
            latest,
            routes: Default::default(),
            forward: Notify::new(),
            candidates,
        });
        topics.insert(target, Arc::downgrade(&topic));
        let d = self.clone();
        tokio::spawn(async move {
            tokio::select! {_=d.cancel.cancelled()=>(),_=topic.latest.closed()=>(),_=topic.run(&d,requests)=>()}
        });
        Ok(rx)
    }
}
