//! BEP 40 canonical peer priority, local to a single torrent.
use super::*;
use std::net::IpAddr;

impl Native {
    pub(in super::super) fn peer_addresses(&self, t: &Torrent) -> [Option<SocketAddr>; 2] {
        let mut ips = if t.store.layout.private {
            [None; 2]
        } else {
            self.dht
                .as_ref()
                .map(|d| d.external_addresses())
                .unwrap_or_default()
        };
        let bound = self.listen.ip();
        if ports::external(bound) {
            ips[usize::from(bound.is_ipv6())] = Some(bound);
        }
        let hints = *t.tracker_addresses.lock();
        std::array::from_fn(|i| {
            ips[i]
                .or(hints[i])
                .map(|ip| SocketAddr::new(ip, self.announce))
        })
    }
}

pub(in super::super) fn rank(local: [Option<SocketAddr>; 2], remote: SocketAddr) -> u32 {
    let Some(own) = local[usize::from(remote.is_ipv6())] else {
        return u32::MAX / 2;
    };
    if !ports::external(remote.ip()) {
        return u32::MAX / 2;
    }
    canonical(own, remote)
}

fn canonical(a: SocketAddr, b: SocketAddr) -> u32 {
    if a.ip() == b.ip() {
        return masked(a.port().to_be_bytes(), b.port().to_be_bytes(), 2);
    }
    match (a.ip(), b.ip()) {
        (IpAddr::V4(x), IpAddr::V4(y)) => masked(x.octets(), y.octets(), 2),
        (IpAddr::V6(x), IpAddr::V6(y)) => masked(x.octets(), y.octets(), 6),
        _ => unreachable!("priority compares addresses of one family"),
    }
}

fn masked<const N: usize>(mut a: [u8; N], mut b: [u8; N], prefix: usize) -> u32 {
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    for i in prefix.max(common + 1)..N {
        a[i] &= 0x55;
        b[i] &= 0x55;
    }
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    crc32c::crc32c_append(crc32c::crc32c(&a), &b)
}

#[test]
fn canonical_vectors() {
    let a = "123.213.32.10:1".parse().unwrap();
    for (peer, expected) in [
        ("98.76.54.32:2", 0xec2d7224),
        ("123.213.32.234:3", 0x99568189),
        ("123.213.32.10:257", crc32c::crc32c(&[0, 1, 1, 1])),
    ] {
        let b = peer.parse().unwrap();
        assert_eq!(canonical(a, b), expected);
        assert_eq!(canonical(b, a), expected);
    }
    let a = "[2606:4700:abcd:abff::ffff]:22".parse().unwrap();
    let b = "[2606:4700:abcd:cdff::ffff]:44".parse().unwrap();
    let bytes =
        hex::decode("26064700abcdab55000000000000555526064700abcdcd550000000000005555").unwrap();
    assert_eq!(canonical(b, a), crc32c::crc32c(&bytes));
    assert_eq!(canonical(a, b), canonical(b, a));
}
