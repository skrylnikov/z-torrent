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
    salt: Vec<u8>,
    latest: watch::Sender<Option<Item>>,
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
            let seq = old.as_ref().and_then(Item::seq);
            if cas.is_some() && cas != seq {
                code = 301;
                return false;
            }
            if item.seq() <= seq {
                return false;
            }
            *old = Some(item);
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
                let send = latest
                    .as_ref()
                    .filter(|v| get && known.is_none_or(|n| Some(n as u64) < v.seq()));
                if let Some(latest) = send {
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
                    if send.is_some_and(|v| v.value().len() + nodes.len() + 288 > 1232) {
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
                    if let Some(item) = &latest {
                        item.fields(&mut out, false, known);
                    }
                    let token = rand::random::<[u8; 16]>();
                    if routes.tokens.len() == 256 {
                        routes.tokens.pop_front();
                    }
                    routes.tokens.push_back((from.ip(), token, Instant::now()));
                    out.extend(b"5:token16:");
                    out.extend(token);
                    if let Some(latest) = send {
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
                Query::Read(self.target, current.as_ref().and_then(Item::seq)),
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
            let item = Item::decode(r, &self.salt).ok()?;
            self.accept(item, None).ok()?;
        } else if let Some(current) = current
            && int(r, b"seq").map(|v| v as u64) < current.seq()
        {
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
        let auth = initial
            .signature()
            .ok_or_else(|| anyhow::anyhow!("topic requires a signed item"))?;
        let mut updates = self.join_topic(auth.key, auth.salt.clone(), Some(initial))?;
        let current = updates
            .borrow_and_update()
            .clone()
            .expect("signed initial item");
        let (tx, rx) = watch::channel(current);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = tx.closed() => break,
                    result = updates.changed() => {
                        if result.is_err() { break; }
                        if let Some(item) = updates.borrow_and_update().clone() {
                            tx.send_replace(item);
                        }
                    }
                }
            }
        });
        Ok(rx)
    }

    /// Join before the first publication. Resolve an existing record once, then follow pushes.
    pub fn subscribe_key(
        self: &Arc<Self>,
        key: [u8; 32],
        salt: Vec<u8>,
    ) -> anyhow::Result<watch::Receiver<Option<Item>>> {
        self.join_topic(key, salt, None)
    }

    fn join_topic(
        self: &Arc<Self>,
        key: [u8; 32],
        salt: Vec<u8>,
        initial: Option<Item>,
    ) -> anyhow::Result<watch::Receiver<Option<Item>>> {
        anyhow::ensure!(
            !self.read_only && salt.len() <= 64,
            "topic requires a writable DHT and valid salt"
        );
        let target = Id20::new(item::mutable_target(&key, &salt));
        let mut topics = self.topics.lock();
        topics.retain(|_, t| t.strong_count() > 0);
        if let Some(topic) = topics.get(&target).and_then(|t| t.upgrade()) {
            let rx = topic.latest.subscribe();
            if let Some(item) = initial {
                let _ = topic.accept(item, None);
            }
            return Ok(rx);
        }
        anyhow::ensure!(topics.len() < 256, "topic limit reached");
        let (latest, rx) = watch::channel(initial);
        let (candidates, requests) = mpsc::channel(16);
        let topic = Arc::new(Topic {
            target,
            salt,
            latest,
            routes: Default::default(),
            forward: Notify::new(),
            candidates,
        });
        topics.insert(target, Arc::downgrade(&topic));
        let d = self.clone();
        let lookup = rx.borrow().is_none();
        tokio::spawn(async move {
            let run = async {
                let initial = async {
                    if lookup && let Ok(Some(item)) = d.get_item(target.0, &topic.salt).await {
                        let _ = topic.accept(item, None);
                    }
                };
                tokio::join!(initial, topic.run(&d, requests));
            };
            tokio::select! {_=d.cancel.cancelled()=>(),_=topic.latest.closed()=>(),_=run=>()}
        });
        Ok(rx)
    }
}
