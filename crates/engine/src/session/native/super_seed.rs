//! BEP 16. The torrent owns the offers, so concurrent peers cannot reserve the same piece.
use super::network::Endpoint;
use std::collections::HashMap;

struct Offer {
    owner: Endpoint,
    requested: bool,
    received: bool,
    shared: bool,
}

pub(super) struct SuperSeed {
    copies: Vec<u32>,
    offers: HashMap<usize, Offer>,
    cursor: usize,
}

impl SuperSeed {
    pub fn new(count: usize) -> Self {
        Self {
            copies: vec![0; count],
            offers: HashMap::new(),
            cursor: 0,
        }
    }

    pub fn offer(&mut self, peer: Endpoint, bits: &[u8], current: Option<usize>) -> Option<usize> {
        if let Some(i) = current
            && self.offers.get(&i).is_some_and(|o| o.owner == peer)
        {
            return current;
        }
        let count = self.copies.len();
        let mut best = None;
        let mut fewest = u32::MAX;
        for i in (self.cursor..count).chain(0..self.cursor) {
            if self.copies[i] >= fewest
                || bits[i / 8] & (128 >> (i % 8)) != 0
                || self.offers.contains_key(&i)
            {
                continue;
            }
            best = Some(i);
            fewest = self.copies[i];
            if fewest == 0 {
                break;
            }
        }
        let i = best?;
        self.cursor = (i + 1) % count;
        self.offers.insert(
            i,
            Offer {
                owner: peer,
                requested: false,
                received: false,
                shared: false,
            },
        );
        Some(i)
    }

    pub fn requested(&mut self, peer: Endpoint, i: usize) -> bool {
        let Some(offer) = self.offers.get_mut(&i) else {
            return false;
        };
        if offer.owner != peer || offer.received {
            return false;
        }
        offer.requested = true;
        true
    }

    /// Return true when a waiting peer may receive another offer.
    pub fn observe(&mut self, peer: Endpoint, i: usize, added: bool) -> bool {
        if !added {
            self.copies[i] -= 1;
            // A BEP 54 withdrawal lets the recipient request its piece again.
            if let Some(offer) = self.offers.get_mut(&i)
                && offer.owner == peer
            {
                offer.received = false;
                offer.requested = false;
                offer.shared = false;
            }
            return false;
        }
        self.copies[i] += 1;
        let Some(offer) = self.offers.get_mut(&i) else {
            return false;
        };
        if offer.owner == peer {
            offer.received = true;
        } else if offer.requested {
            // The forwarded HAVE may arrive before the owner's acknowledgement.
            offer.shared = true;
        }
        // An initial bitfield can also reveal that the peer already had our offer.
        if offer.received && (offer.shared || !offer.requested) {
            self.offers.remove(&i);
            return true;
        }
        false
    }

    pub fn leave(&mut self, peer: Endpoint) {
        self.offers.retain(|_, offer| offer.owner != peer);
    }
}

#[test]
fn prioritizes_rare_pieces_and_releases_abandoned_offers() {
    let a = Endpoint::Ip(([127, 0, 0, 1], 1).into());
    let b = Endpoint::Ip(([127, 0, 0, 1], 2).into());
    let c = Endpoint::Ip(([127, 0, 0, 1], 3).into());
    let mut seed = SuperSeed::new(3);
    seed.observe(a, 0, true);
    seed.observe(b, 0, true);
    seed.observe(c, 1, true);
    assert_eq!(seed.offer(c, &[0x40], None), Some(2));
    assert_eq!(seed.offer(a, &[0x80], None), Some(1));
    assert_eq!(seed.offer(b, &[0x80], None), None);
    seed.leave(c);
    seed.observe(c, 1, false);
    assert_eq!(seed.offer(b, &[0x80], None), Some(2));
    assert!(!seed.requested(a, 2));
    assert!(seed.requested(b, 2));
    assert!(!seed.observe(b, 2, true));
    assert!(!seed.requested(b, 2));
    assert!(!seed.observe(b, 2, false));
    assert!(seed.requested(b, 2));
    assert!(!seed.observe(a, 2, true));
    assert!(seed.observe(b, 2, true));
    assert_eq!(seed.offer(b, &[0xa0], Some(2)), None);
    seed.leave(a);
    assert_eq!(seed.offer(b, &[0xa0], None), Some(1));
}
