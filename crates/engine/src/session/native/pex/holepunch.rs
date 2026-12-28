//! BEP 55. Relay only between current contacts of this public swarm.
use super::*;
use tokio::sync::mpsc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Message {
    Rendezvous(SocketAddr),
    Connect(SocketAddr),
    Error(SocketAddr, u32),
}

impl Message {
    fn parse(body: &[u8]) -> Option<Self> {
        let (&kind, rest) = body.split_first()?;
        let ip = match rest {
            [0, a, b, c, d, ..] if body.len() == 12 => IpAddr::from([*a, *b, *c, *d]),
            [1, ..] if body.len() == 24 => IpAddr::from(<[u8; 16]>::try_from(&body[2..18]).ok()?),
            _ => return None,
        };
        let tail = &body[body.len() - 6..];
        let addr = SocketAddr::new(ip, u16::from_be_bytes([tail[0], tail[1]]));
        let code = u32::from_be_bytes(tail[2..].try_into().ok()?);
        match (kind, code) {
            (0, 0) => Some(Self::Rendezvous(addr)),
            (1, 0) => Some(Self::Connect(addr)),
            (2, 1..=4) => Some(Self::Error(addr, code)),
            _ => None,
        }
    }

    fn encode(self) -> Vec<u8> {
        let (kind, addr, code) = match self {
            Self::Rendezvous(a) => (0, a, 0),
            Self::Connect(a) => (1, a, 0),
            Self::Error(a, code) => (2, a, code),
        };
        let mut body = vec![kind, u8::from(addr.is_ipv6())];
        compact(&mut body, addr);
        body.extend_from_slice(&code.to_be_bytes());
        body
    }
}

fn public(addr: SocketAddr) -> bool {
    addr.port() >= 1024 && ports::external(addr.ip()) && addr.ip() == addr.ip().to_canonical()
}

impl Contact {
    fn endpoint(&self, addr: SocketAddr) -> SocketAddr {
        SocketAddr::new(addr.ip(), self.port)
    }

    fn send(&self, msg: Message) -> bool {
        self.hole_id.is_some() && self.tx.as_ref().is_some_and(|tx| tx.try_send(msg).is_ok())
    }
}

impl Swarm {
    pub fn rendezvous(&self, target: SocketAddr) {
        if !public(target) {
            return;
        }
        let mut contacts = self.contacts.lock();
        for c in contacts.values_mut() {
            if c.hints.contains(&target)
                && c.hole_id.is_some()
                && c.last_request.is_none_or(|t| t.elapsed() >= PERIOD)
                && c.send(Message::Rendezvous(target))
            {
                c.last_request = Some(Instant::now());
                break;
            }
        }
    }
}

impl Exchange<'_> {
    pub fn enable_holepunch(&mut self) {
        let (tx, rx) = mpsc::channel(8);
        self.swarm.contacts.lock().get_mut(&self.addr).unwrap().tx = Some(tx);
        self.rx = Some(rx);
    }

    pub async fn outgoing(&mut self) -> Option<(u8, Vec<u8>)> {
        let msg = self.rx.as_mut()?.recv().await?;
        let id = self.swarm.contacts.lock().get(&self.addr)?.hole_id?;
        Some((id, msg.encode()))
    }

    pub fn holepunch(&mut self, body: &[u8], local: SocketAddr) {
        let Some(msg) = Message::parse(body) else {
            return;
        };
        let contacts = self.swarm.contacts.lock();
        let Some(sender) = contacts.get(&self.addr) else {
            return;
        };
        if sender.hole_id.is_none() || sender.tx.is_none() {
            return;
        }
        let (target, last) = match msg {
            Message::Error(..) => return,
            Message::Connect(a) => (a, &mut self.last_connect),
            Message::Rendezvous(a) => (a, &mut self.last_relay),
        };
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        *last = Some(Instant::now());
        let other = contacts
            .iter()
            .find(|(addr, c)| c.endpoint(**addr) == target);
        let source = sender.endpoint(self.addr);
        if matches!(msg, Message::Connect(_)) {
            if public(target) && target != local && target != source && other.is_none() {
                let mut pending = self.swarm.punches.lock();
                if pending.len() < 8 && !pending.contains(&target) {
                    pending.push(target);
                    self.swarm.punch_ready.notify_one();
                }
            }
            return;
        }
        let code = if target == local {
            4
        } else if !public(target)
            || !public(source)
            || source == target
            || target.is_ipv4() != source.is_ipv4()
        {
            1
        } else if let Some((_, peer)) = other {
            if peer.send(Message::Connect(source)) {
                sender.send(Message::Connect(target));
                return;
            }
            3
        } else {
            2
        };
        sender.send(Message::Error(target, code));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;
    #[test]
    fn exact_wire_format() {
        let v4 = "1.2.3.4:6881".parse().unwrap();
        let data = [2, 0, 1, 2, 3, 4, 0x1a, 0xe1, 0, 0, 0, 3];
        assert_eq!(Message::Error(v4, 3).encode(), data);
        assert_eq!(Message::parse(&data), Some(Message::Error(v4, 3)));
        assert_eq!(Message::parse(&data[..11]), None);
        let v6 = Message::Connect("[2606:4700::1]:6881".parse().unwrap());
        assert_eq!(Message::parse(&v6.encode()), Some(v6));
        let mut bad = v6.encode();
        bad[23] = 1;
        assert_eq!(Message::parse(&bad), None);
    }

    fn contact(s: &Swarm, addr: SocketAddr) -> Exchange<'_> {
        let mut p = Exchange::new(s, addr, true, true);
        p.enable_holepunch();
        p.handshake(b"d1:md12:ut_holepunchi17e6:ut_pexi2eee");
        p
    }

    #[tokio::test]
    async fn relay_and_connect_via_pex_only() {
        let a = "1.2.3.4:6881".parse().unwrap();
        let b = "5.6.7.8:6882".parse().unwrap();
        let r = "9.8.7.6:6883".parse().unwrap();
        let (initiator, relay, target) = (Swarm::default(), Swarm::default(), Swarm::default());
        let mut first = contact(&initiator, r);
        let mut left = contact(&relay, a);
        let mut right = contact(&relay, b);
        let mut last = contact(&target, r);
        first.receive(&left.update(Instant::now()).unwrap().1);
        initiator.rendezvous(b);
        let (id, request) = first.outgoing().now_or_never().unwrap().unwrap();
        assert_eq!(id, 17);
        assert_eq!(Message::parse(&request), Some(Message::Rendezvous(b)));
        left.holepunch(&request, r);
        first.holepunch(&left.outgoing().now_or_never().unwrap().unwrap().1, a);
        last.holepunch(&right.outgoing().now_or_never().unwrap().unwrap().1, b);
        assert_eq!(*initiator.punches.lock(), [b]);
        assert_eq!(*target.punches.lock(), [a]);
        initiator.rendezvous(b);
        assert!(first.rx.as_mut().unwrap().try_recv().is_err());
    }

    #[tokio::test]
    async fn reject_local_and_unsupported_peers() {
        let swarm = Swarm::default();
        let local = "1.2.3.4:6881".parse().unwrap();
        let a = "5.6.7.8:6882".parse().unwrap();
        let b = "9.8.7.6:6883".parse().unwrap();
        let mut sender = contact(&swarm, a);
        sender.holepunch(
            &Message::Connect("127.0.0.1:9999".parse().unwrap()).encode(),
            local,
        );
        assert!(swarm.punches.lock().is_empty());
        let _other = Exchange::new(&swarm, b, true, true);
        sender.holepunch(&Message::Rendezvous(b).encode(), local);
        assert_eq!(
            Message::parse(&sender.outgoing().now_or_never().unwrap().unwrap().1),
            Some(Message::Error(b, 3))
        );
        sender.handshake(b"d1:md12:ut_holepunchi0eee");
        sender.last_connect = None;
        sender.holepunch(
            &Message::Connect("1.2.3.5:9999".parse().unwrap()).encode(),
            local,
        );
        assert!(swarm.punches.lock().is_empty());
    }
}
