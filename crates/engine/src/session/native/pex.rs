//! BEP 11. Keep referrals separate from connected peers and from discovery
//! through trackers/DHT so a drop can only withdraw the sender's own hints.
mod holepunch;
use super::*;
use crate::meta::{blob, field, int};
use network::Endpoint;
use std::net::{IpAddr, Ipv6Addr};
use tokio::sync::Notify;
use tokio::sync::mpsc;

const PERIOD: Duration = Duration::from_secs(60);
const LIMIT: usize = 50;

fn scope(ip: IpAddr) -> u8 {
    match ip.to_canonical() {
        a if a.is_loopback() => 2,
        IpAddr::V4(a) if a.is_private() || a.is_link_local() => 1,
        IpAddr::V6(a) if a.is_unique_local() || a.is_unicast_link_local() => 1,
        _ => 0,
    }
}

fn addresses(body: &[u8], keys: [&[u8]; 2]) -> impl Iterator<Item = SocketAddr> {
    let v4 = blob(body, keys[0])
        .unwrap_or_default()
        .as_chunks::<6>()
        .0
        .iter()
        .map(|p| SocketAddr::from(([p[0], p[1], p[2], p[3]], u16::from_be_bytes([p[4], p[5]]))));
    let v6 = blob(body, keys[1])
        .unwrap_or_default()
        .as_chunks::<18>()
        .0
        .iter()
        .map(|p| {
            let ip = Ipv6Addr::from(<[u8; 16]>::try_from(&p[..16]).unwrap());
            SocketAddr::new(
                IpAddr::V6(ip).to_canonical(),
                u16::from_be_bytes([p[16], p[17]]),
            )
        });
    v4.chain(v6).take(LIMIT)
}

#[derive(Default)]
struct Contact {
    hole_id: Option<u8>,
    tx: Option<mpsc::Sender<holepunch::Message>>,
    last_request: Option<Instant>,
    port: u16,
    flags: u8,
    hints: HashSet<SocketAddr>,
}

#[derive(Default)]
pub(super) struct Swarm {
    pub punches: Mutex<Vec<SocketAddr>>,
    pub punch_ready: Notify,
    contacts: Mutex<HashMap<SocketAddr, Contact>>,
    pub found: Notify,
    pub changed: Notify,
}

impl Swarm {
    pub fn remove(&self, addr: Endpoint) {
        if let Endpoint::Ip(ip) = addr
            && let Some(c) = self.contacts.lock().remove(&ip)
        {
            if !c.hints.is_empty() {
                self.found.notify_one();
            }
            self.changed.notify_waiters();
        }
    }

    pub fn candidates(&self) -> HashSet<SocketAddr> {
        self.contacts
            .lock()
            .values()
            .flat_map(|c| c.hints.iter().copied())
            .collect()
    }
}

pub(super) struct Exchange<'a> {
    swarm: &'a Swarm,
    addr: SocketAddr,
    sent: HashSet<SocketAddr>,
    id: Option<u8>,
    last_received: Option<Instant>,
    rx: Option<mpsc::Receiver<holepunch::Message>>,
    last_relay: Option<Instant>,
    last_connect: Option<Instant>,
    pub next: Option<Instant>,
}

impl<'a> Exchange<'a> {
    pub fn new(swarm: &'a Swarm, addr: SocketAddr, outgoing: bool, utp: bool) -> Self {
        swarm.contacts.lock().insert(
            addr,
            Contact {
                port: if outgoing || utp { addr.port() } else { 0 },
                flags: if outgoing { 16 } else { 0 } | if utp { 4 } else { 0 },
                ..Default::default()
            },
        );
        if outgoing {
            swarm.changed.notify_waiters();
        }
        Self {
            swarm,
            addr,
            sent: HashSet::new(),
            id: None,
            last_received: None,
            rx: None,
            last_relay: None,
            last_connect: None,
            next: None,
        }
    }

    pub fn handshake(&mut self, dict: &[u8]) {
        if let Some(id) = field(dict, b"m").and_then(|m| int(m, b"ut_pex")) {
            self.id = u8::try_from(id).ok().filter(|v| *v != 0);
        }
        let mut contacts = self.swarm.contacts.lock();
        let c = contacts.get_mut(&self.addr).unwrap();
        if let Some(id) = field(dict, b"m").and_then(|m| int(m, b"ut_holepunch")) {
            c.hole_id = u8::try_from(id).ok().filter(|v| *v != 0);
            if c.hole_id.is_some() {
                c.flags |= 8;
            } else {
                c.flags &= !8;
            }
        }
        if int(dict, b"e") == Some(1) {
            c.flags |= 1;
        }
        if let Some(upload_only) = int(dict, b"upload_only") {
            c.flags = (c.flags & !2) | if upload_only == 1 { 2 } else { 0 };
        }
        if c.flags & (16 | 4) == 0
            && let Some(port) = int(dict, b"p").and_then(|p| u16::try_from(p).ok())
        {
            c.port = port;
            self.swarm.changed.notify_waiters();
        }
    }

    pub fn receive(&mut self, body: &[u8]) {
        if self.last_received.is_some_and(|at| at.elapsed() < PERIOD) {
            return;
        }
        self.last_received = Some(Instant::now());
        let mut contacts = self.swarm.contacts.lock();
        let c = contacts.get_mut(&self.addr).unwrap();
        for addr in addresses(body, [b"dropped", b"dropped6"]) {
            c.hints.remove(&addr);
        }
        for addr in addresses(body, [b"added", b"added6"]) {
            if addr.port() != 0
                && addr != self.addr
                && scope(addr.ip()) <= scope(self.addr.ip())
                && c.hints.len() < 128
            {
                c.hints.insert(addr);
            }
        }
        self.swarm.found.notify_one();
    }

    pub fn enabled(&self) -> bool {
        self.id.is_some()
    }

    pub fn update(&mut self, now: Instant) -> Option<(u8, Vec<u8>)> {
        let id = self.id?;
        if self.next.is_some_and(|at| at > now) {
            return None;
        }
        self.next = None;
        let mut live = HashMap::new();
        for (&addr, c) in self.swarm.contacts.lock().iter() {
            if addr != self.addr && c.port != 0 && scope(addr.ip()) <= scope(self.addr.ip()) {
                live.insert(SocketAddr::new(addr.ip().to_canonical(), c.port), c.flags);
            }
        }
        let mut fields: [Vec<u8>; 6] = Default::default();
        for (&addr, &flag) in live
            .iter()
            .filter(|(a, _)| !self.sent.contains(*a))
            .take(LIMIT)
        {
            let at = if addr.is_ipv4() { 0 } else { 2 };
            compact(&mut fields[at], addr);
            fields[at + 1].push(flag);
        }
        let dropped: Vec<_> = self
            .sent
            .iter()
            .filter(|a| !live.contains_key(a))
            .take(LIMIT)
            .copied()
            .collect();
        for addr in dropped {
            compact(&mut fields[4 + usize::from(addr.is_ipv6())], addr);
            self.sent.remove(&addr);
        }
        if fields.iter().all(Vec::is_empty) {
            return None;
        }
        let mut body = vec![b'd'];
        for (k, v) in [
            "added", "added.f", "added6", "added6.f", "dropped", "dropped6",
        ]
        .iter()
        .zip(fields)
        {
            if !v.is_empty() {
                storage::encode(&mut body, k.as_bytes());
                storage::encode(&mut body, &v);
            }
        }
        body.push(b'e');
        self.sent.extend(addresses(&body, [b"added", b"added6"]));
        self.next = Some(now + PERIOD);
        Some((id, body))
    }
}

fn compact(out: &mut Vec<u8>, addr: SocketAddr) {
    match addr.ip() {
        IpAddr::V4(a) => out.extend_from_slice(&a.octets()),
        IpAddr::V6(a) => out.extend_from_slice(&a.octets()),
    }
    out.extend_from_slice(&addr.port().to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn v4_v6_deltas_use_remote_id_and_throttle_updates() {
        let swarm = Swarm::default();
        let receiver = "127.0.0.1:42".parse().unwrap();
        let a = "127.0.0.1:123".parse().unwrap();
        let b = "[::1]:234".parse().unwrap();
        let mut exchange = Exchange::new(&swarm, receiver, true, false);
        exchange.handshake(b"d1:md6:ut_pexi19eee");
        Exchange::new(&swarm, a, true, false);
        Exchange::new(&swarm, b, true, true);
        let at = Instant::now();
        let (id, body) = exchange.update(at).unwrap();
        assert_eq!(id, 19);
        assert_eq!(
            addresses(&body, [b"added", b"added6"]).collect::<Vec<_>>(),
            vec![a, b]
        );
        assert_eq!(blob(&body, b"added6.f"), Some([20u8].as_slice()));
        let received = Swarm::default();
        let mut peer = Exchange::new(&received, receiver, true, false);
        peer.receive(&body);
        assert_eq!(received.candidates(), HashSet::from([a, b]));
        swarm.remove(Endpoint::Ip(a));
        swarm.remove(Endpoint::Ip(b));
        assert!(exchange.update(at + Duration::from_secs(59)).is_none());
        let (_, body) = exchange.update(at + PERIOD).unwrap();
        assert_eq!(
            addresses(&body, [b"dropped", b"dropped6"]).collect::<Vec<_>>(),
            vec![a, b]
        );
        peer.last_received = None;
        peer.receive(&body);
        assert!(received.candidates().is_empty());
        assert!(exchange.update(at + PERIOD * 2).is_none());
    }

    #[test]
    fn private_endpoints_are_not_sent_to_public_peers() {
        let swarm = Swarm::default();
        let mut peer = Exchange::new(&swarm, "192.0.2.1:80".parse().unwrap(), true, false);
        peer.handshake(b"d1:md6:ut_pexi4eee");
        Exchange::new(&swarm, "127.0.0.1:10".parse().unwrap(), true, false);
        Exchange::new(&swarm, "10.0.0.1:10".parse().unwrap(), true, false);
        assert!(peer.update(Instant::now()).is_none());
        peer.receive(b"d5:added6:\x7f\x00\x00\x01\x00\x0ae");
        assert!(swarm.candidates().is_empty());
    }
}
