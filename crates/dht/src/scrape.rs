use super::*;
use sha1::{Digest, Sha1};

/// BEP 33 estimates from the union of responding nodes' Bloom filters.
#[derive(Debug, Serialize)]
pub struct DhtScrape {
    pub seeds: usize,
    pub peers: usize,
    pub responses: usize,
}

#[derive(Clone)]
pub(super) struct Bloom(pub [u8; 256]);

impl Default for Bloom {
    fn default() -> Self {
        Self([0; 256])
    }
}

impl Bloom {
    pub fn add(&mut self, ip: IpAddr) {
        let hash = match ip.to_canonical() {
            IpAddr::V4(v) => Sha1::digest(v.octets()),
            IpAddr::V6(v) => Sha1::digest(v.octets()),
        };
        for [a, b] in [[hash[0], hash[1]], [hash[2], hash[3]]] {
            let bit = usize::from(u16::from_le_bytes([a, b])) % 2048;
            self.0[bit / 8] |= 1 << (bit % 8);
        }
    }

    fn count(&self) -> f64 {
        let zero = self.0.iter().map(|b| b.count_zeros()).sum::<u32>();
        if zero == 2048 {
            return 0.0;
        }
        (f64::from(zero.max(1)) / 2048.0).ln() / (2.0 * (2047_f64 / 2048.0).ln())
    }
}

#[derive(Default)]
pub(super) struct Filters {
    pub seeds: Bloom,
    pub peers: Bloom,
    responses: usize,
}

impl Filters {
    pub fn merge(&mut self, r: &[u8]) {
        let (Some(seeds), Some(peers)) = (blob(r, b"BFsd"), blob(r, b"BFpe")) else {
            return;
        };
        if [seeds, peers]
            .iter()
            .any(|b| b.len() != 256 || b.iter().all(|v| *v == 255))
        {
            return;
        }
        for (filter, bytes) in [(&mut self.seeds, seeds), (&mut self.peers, peers)] {
            for (dst, src) in filter.0.iter_mut().zip(bytes) {
                *dst |= *src;
            }
        }
        self.responses += 1;
    }

    pub fn finish(self) -> Option<DhtScrape> {
        (self.responses > 0).then(|| DhtScrape {
            seeds: self.seeds.count().round() as usize,
            peers: self.peers.count().round() as usize,
            responses: self.responses,
        })
    }
}

#[test]
fn bep33_reference_set() {
    let mut filter = Bloom::default();
    for i in 0..=255 {
        filter.add(IpAddr::from([192, 0, 2, i]));
    }
    for i in 0..=999 {
        filter.add(IpAddr::from([0x2001u16, 0xdb8, 0, 0, 0, 0, 0, i]));
    }
    assert_eq!(&filter.0[..4], &[0xf6, 0xc3, 0xf5, 0xea]);
    assert!((filter.count() - 1224.9308).abs() < 0.0001);
}
