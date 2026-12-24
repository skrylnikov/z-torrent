//! BEP 6. Receiving ALLOWED_FAST does not imply the piece is available.
use super::*;
use bytes::BufMut;
use network::Endpoint;

fn generate(addr: Endpoint, swarm: Id20, count: usize) -> Vec<usize> {
    let Endpoint::Ip(addr) = addr else {
        return vec![];
    };
    let std::net::IpAddr::V4(ip) = addr.ip().to_canonical() else {
        return vec![];
    };
    let mut prefix = ip.octets();
    prefix[3] = 0;
    let mut digest = Sha1::new()
        .chain_update(prefix)
        .chain_update(swarm.0)
        .finalize();
    let mut result = Vec::new();
    while result.len() < count.min(10) {
        for word in digest.chunks_exact(4) {
            let index = u32::from_be_bytes(word.try_into().unwrap()) as usize % count;
            if !result.contains(&index) {
                result.push(index);
            }
            if result.len() == count.min(10) {
                break;
            }
        }
        digest = Sha1::digest(digest);
    }
    result
}

#[derive(Default)]
pub(super) struct Fast {
    pub granted: Vec<usize>,
    pub allowed: Vec<usize>,
    pub suggested: Option<usize>,
    pub rejected: HashSet<usize>,
}

impl Fast {
    pub fn grant(&mut self, out: &mut Vec<u8>, addr: Endpoint, hash: Id20, count: usize) {
        self.granted = generate(addr, hash, count);
        for &i in &self.granted {
            out.put_u32(5);
            out.push(17);
            out.put_u32(i as u32);
        }
    }

    pub fn available(&self, bits: &[u8], i: usize, choked: bool) -> bool {
        bits[i / 8] & (128 >> (i % 8)) != 0
            && (!choked || self.allowed.contains(&i))
            && !self.rejected.contains(&i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_fast_set() {
        let ip = Endpoint::Ip("80.4.4.200:1".parse().unwrap());
        let hash = Id20::new([0xaa; 20]);
        assert_eq!(
            &generate(ip, hash, 1313)[..9],
            &[1059, 431, 808, 1217, 287, 376, 1188, 353, 508]
        );
        assert_eq!(generate(ip, hash, 1), [0]);
    }
}
