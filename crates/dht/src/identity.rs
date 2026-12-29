//! BEP 42. Each address family can observe a different external address.
use super::*;

pub(super) fn bind(mut id: Id20, ip: IpAddr) -> Id20 {
    let r = u64::from(id.0[19] & 7);
    let crc = match ip.to_canonical() {
        IpAddr::V4(v) => {
            crc32c::crc32c(&((v.to_bits() & 0x030f3fff) | ((r as u32) << 29)).to_be_bytes())
        }
        IpAddr::V6(v) => crc32c::crc32c(
            &(((v.to_bits() >> 64) as u64 & 0x0103070f1f3f7fff) | (r << 61)).to_be_bytes(),
        ),
    }
    .to_be_bytes();
    id.0[..2].copy_from_slice(&crc[..2]);
    id.0[2] = (crc[2] & 0xf8) | (id.0[2] & 7);
    id
}

pub(super) fn valid(id: Id20, ip: IpAddr) -> bool {
    !external(ip) || bind(id, ip) == id
}

#[derive(Default)]
pub(super) struct Votes(Vec<(u64, IpAddr, Instant)>, Option<(IpAddr, Instant)>);

impl Votes {
    pub fn confirmed(&self) -> Option<IpAddr> {
        self.1
            .filter(|(_, seen)| seen.elapsed().as_secs() < 600)
            .map(|(ip, _)| ip)
    }
    pub fn record(&mut self, source: IpAddr, reported: IpAddr) -> bool {
        if source.is_ipv4() != reported.is_ipv4() || !external(reported) || !external(source) {
            return false;
        }
        // One vote per IPv4 /24 or IPv6 /48, only from matched transactions.
        let network = match source {
            IpAddr::V4(v) => u64::from(v.to_bits() >> 8),
            IpAddr::V6(v) => (v.to_bits() >> 80) as u64,
        };
        self.0
            .retain(|(n, _, t)| *n != network && t.elapsed().as_secs() < 600);
        if self.0.len() >= 32 {
            self.0.remove(0);
        }
        self.0.push((network, reported, Instant::now()));
        let count = self.0.iter().filter(|(_, ip, _)| *ip == reported).count();
        let confirmed = count >= 3 && count * 2 > self.0.len();
        if confirmed {
            self.1 = Some((reported, Instant::now()));
        }
        confirmed
    }
}
