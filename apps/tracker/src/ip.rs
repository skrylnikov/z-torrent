use crate::{App, registry::*};
use axum::{
    extract::{ConnectInfo, RawQuery, State},
    http::HeaderMap,
};
use percent_encoding::percent_decode;
use ring::hmac;
use serde::Serialize;
use serde_bytes::ByteBuf;
use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    time::Instant,
};
use tokio::net::UdpSocket;

fn address(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(v) => v.octets().to_vec(),
        IpAddr::V6(v) => v.octets().to_vec(),
    }
}

fn compact(peers: &[Peer], v6: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for p in peers.iter().filter(|p| p.addr.is_ipv6() == v6) {
        out.extend(address(p.addr.ip()));
        out.extend(p.addr.port().to_be_bytes());
    }
    out
}

fn encode(value: impl Serialize) -> Vec<u8> {
    let mut body = Vec::new();
    bencode::bencode_serialize_to_writer(value, &mut body).expect("serializable tracker response");
    body
}

#[derive(Serialize)]
struct WirePeer {
    ip: String,
    port: u16,
    #[serde(rename = "peer id", skip_serializing_if = "Option::is_none")]
    id: Option<ByteBuf>,
}

#[derive(Serialize)]
struct Response<P> {
    complete: u32,
    incomplete: u32,
    interval: u32,
    #[serde(rename = "external ip")]
    external: ByteBuf,
    peers: P,
    #[serde(skip_serializing_if = "Option::is_none")]
    peers6: Option<ByteBuf>,
}

fn fields(query: &str) -> impl Iterator<Item = (&str, &str)> {
    query.split('&').filter_map(|s| s.split_once('='))
}
fn decode(s: &str) -> Result<Id> {
    let raw = s.replace('+', " ");
    percent_decode(raw.as_bytes())
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "invalid binary id")
}

fn announce(reg: &Registry, ip: IpAddr, query: &str) -> Result<Vec<u8>> {
    let get = |key| fields(query).find(|(k, _)| *k == key).map(|p| p.1);
    let hash = decode(get("info_hash").ok_or("missing hash")?)?;
    let event = get("event").unwrap_or("");
    let port = get("port")
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|p| *p > 0)
        .ok_or("invalid port")?;
    let peer = Peer {
        id: decode(get("peer_id").ok_or("missing peer id")?)?,
        addr: SocketAddr::new(ip, port),
        seed: get("left") == Some("0") || event == "completed",
        partial: event == "paused",
        session: None,
        seen: Instant::now(),
    };
    let want = get("numwant")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50)
        .min(100);
    let (stats, peers) = reg.announce(hash, peer.clone(), event, want, Transport::Http)?;
    reg.notify(hash, &peer, &peers);
    let external = ByteBuf::from(address(ip));
    if get("compact") == Some("1") {
        Ok(encode(Response {
            external,
            complete: stats.complete,
            incomplete: stats.incomplete,
            interval: INTERVAL,
            peers: ByteBuf::from(compact(&peers, false)),
            peers6: Some(ByteBuf::from(compact(&peers, true))),
        }))
    } else {
        let ids = get("no_peer_id") != Some("1");
        let list: Vec<_> = peers
            .iter()
            .map(|p| WirePeer {
                ip: p.addr.ip().to_string(),
                port: p.addr.port(),
                id: ids.then(|| ByteBuf::from(p.id)),
            })
            .collect();
        Ok(encode(Response {
            external,
            complete: stats.complete,
            incomplete: stats.incomplete,
            interval: INTERVAL,
            peers: list,
            peers6: None,
        }))
    }
}

fn scrape(reg: &Registry, query: &str) -> Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Scrape {
        files: BTreeMap<ByteBuf, Stats>,
        flags: BTreeMap<&'static str, u32>,
    }
    let mut files = BTreeMap::new();
    for (_, v) in fields(query).filter(|(k, _)| *k == "info_hash") {
        if files.len() >= MAX_QUERY {
            return Err("too many hashes");
        }
        let id = decode(v)?;
        files.insert(ByteBuf::from(id), reg.stats(id));
    }
    if files.is_empty() {
        return Err("info_hash required");
    }
    Ok(encode(Scrape {
        files,
        flags: BTreeMap::from([("min_request_interval", INTERVAL)]),
    }))
}

pub async fn http(
    State(app): State<App>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    RawQuery(query): RawQuery,
) -> Vec<u8> {
    let query = query.unwrap_or_default();
    let result = if query.len() > 32768 {
        Err("query too long")
    } else if uri.path() == "/scrape" {
        scrape(&app.reg, &query)
    } else {
        announce(&app.reg, app.ip(addr, &headers), &query)
    };
    result.unwrap_or_else(|e| encode(BTreeMap::from([("failure reason", e)])))
}

fn cookie(key: &hmac::Key, ip: IpAddr, minute: u64) -> [u8; 8] {
    let mut bytes = address(ip);
    bytes.extend(minute.to_be_bytes());
    hmac::sign(key, &bytes).as_ref()[..8].try_into().unwrap()
}

fn packet(reg: &Registry, key: &hmac::Key, minute: u64, ip: IpAddr, b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 16 {
        return None;
    }
    let word = |i| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
    let action = word(8);
    let mut out = b[8..16].to_vec();
    if action == 0 && b[..8] == 0x41727101980u64.to_be_bytes() {
        out.extend(cookie(key, ip, minute));
        return Some(out);
    }
    if b[..8] != cookie(key, ip, minute) && b[..8] != cookie(key, ip, minute.saturating_sub(1)) {
        return None;
    }
    match action {
        1 if b.len() >= 98 => {
            let mut opts = &b[98..];
            while let Some((&tag, rest)) = opts.split_first() {
                opts = match tag {
                    0 => break,
                    1 => rest,
                    _ => rest.get(1 + usize::from(*rest.first()?)..)?,
                };
            }
            let hash = b[16..36].try_into().ok()?;
            let event =
                *["update", "completed", "started", "stopped", "paused"].get(word(80) as usize)?;
            let port = u16::from_be_bytes(b[96..98].try_into().ok()?);
            if port == 0 {
                return None;
            }
            let peer = Peer {
                id: b[36..56].try_into().ok()?,
                addr: SocketAddr::new(ip, port),
                session: None,
                seed: b[64..72] == [0; 8] || event == "completed",
                partial: event == "paused",
                seen: Instant::now(),
            };
            let want = match word(92) {
                u32::MAX => 50,
                v => v.min(if ip.is_ipv6() { 64 } else { 100 }) as usize,
            };
            let (stats, peers) = reg
                .announce(hash, peer.clone(), event, want, Transport::Udp)
                .ok()?;
            reg.notify(hash, &peer, &peers);
            for v in [INTERVAL, stats.incomplete, stats.complete] {
                out.extend(v.to_be_bytes());
            }
            out.extend(compact(&peers, ip.is_ipv6()));
        }
        2 if (36..=16 + 20 * 74).contains(&b.len()) && (b.len() - 16).is_multiple_of(20) => {
            for &hash in b[16..].as_chunks::<20>().0 {
                let stats = reg.stats(hash);
                for v in [stats.complete, stats.downloaded, stats.incomplete] {
                    out.extend(v.to_be_bytes());
                }
            }
        }
        _ => {
            out[..4].copy_from_slice(&3u32.to_be_bytes());
            out.extend(b"invalid request");
        }
    }
    Some(out)
}

pub async fn udp(socket: UdpSocket, reg: std::sync::Arc<Registry>) -> std::io::Result<()> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, &rand::random::<[u8; 32]>());
    let start = Instant::now();
    let mut buf = [0; 2049];
    loop {
        let (n, from) = socket.recv_from(&mut buf).await?;
        if n < buf.len()
            && let Some(reply) = packet(
                &reg,
                &key,
                start.elapsed().as_secs() / 60,
                from.ip().to_canonical(),
                &buf[..n],
            )
        {
            let _ = socket.send_to(&reply, from).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_uses_binary_ids_and_respects_numwant() {
        let reg = Registry::default();
        let ip = "127.0.0.1".parse().unwrap();
        let query = format!(
            "info_hash={}&peer_id={}&port=9000&left=0",
            "%00%FF".repeat(10),
            "a".repeat(20)
        );
        announce(&reg, ip, &query).unwrap();
        let read = query
            .replace(&"a".repeat(20), &"b".repeat(20))
            .replace("9000", "8000")
            .replace("left=0", "left=1");
        let body = announce(&reg, ip, &format!("{read}&compact=1&numwant=0")).unwrap();
        assert!(body.windows(8).any(|s| s == b"5:peers0"));
        let body = announce(&reg, ip, &format!("{read}&compact=0&no_peer_id=1")).unwrap();
        assert!(String::from_utf8_lossy(&body).contains("4:porti9000e"));
        assert!(!String::from_utf8_lossy(&body).contains("peer id"));
        assert_eq!(reg.counts(), (1, 2));
        assert!(scrape(&reg, "").is_err());
        assert!(announce(&reg, ip, "info_hash=bad").is_err());
    }

    #[test]
    fn ipv6_udp_announce_validates_cookie_and_options() {
        let reg = Registry::default();
        let ip = "::1".parse().unwrap();
        let key = hmac::Key::new(hmac::HMAC_SHA256, &[0; 32]);
        let mut b = [0; 98];
        b[..8].copy_from_slice(&0x41727101980u64.to_be_bytes());
        let reply = packet(&reg, &key, 1, ip, &b[..16]).unwrap();
        b[..8].copy_from_slice(&reply[8..]);
        b[11] = 1;
        b[97] = 42;
        assert!(packet(&reg, &key, 3, ip, &b).is_none());
        assert!(packet(&reg, &key, 1, "127.0.0.1".parse().unwrap(), &b).is_none());
        let mut bad = b.to_vec();
        bad.extend([2, 4, 0]);
        assert!(packet(&reg, &key, 1, ip, &bad).is_none());
        assert_eq!(reg.counts(), (0, 0));
        packet(&reg, &key, 2, ip, &b).unwrap();
        b[36] = 1;
        b[71] = 1;
        b[95] = 1;
        b[97] = 43;
        let reply = packet(&reg, &key, 2, ip, &b).unwrap();
        assert_eq!(&reply[20..36], address(ip));
        assert_eq!(&reply[36..], &[0, 42]);
    }
}
