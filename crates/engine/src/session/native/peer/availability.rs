use super::network::Endpoint;
use super::{Relaxed, Strategy, Torrent, Traffic};

// Keep the remote bitfield and the swarm's availability counters in sync,
// including when exchange() is dropped on pause or connection failure.
pub(super) struct RemotePieces<'a> {
    torrent: &'a Torrent,
    traffic: &'a Traffic,
    addr: Endpoint,
    pub(super) bits: Vec<u8>,
    counted: bool,
}

fn piece_count(bits: &[u8], total: usize) -> usize {
    let full = total / 8;
    let tail = total % 8;
    let count: usize = bits[..full].iter().map(|b| b.count_ones() as usize).sum();
    if tail == 0 {
        count
    } else {
        count + (bits[full] >> (8 - tail)).count_ones() as usize
    }
}

impl<'a> RemotePieces<'a> {
    pub(super) fn new(torrent: &'a Torrent, traffic: &'a Traffic, addr: Endpoint) -> Self {
        let p = torrent.progress.lock();
        Self {
            torrent,
            traffic,
            bits: vec![0; torrent.store.layout.count().div_ceil(8)],
            addr,
            counted: p.strategy() == Strategy::Rarest || p.super_seed.is_some(),
        }
    }

    pub(super) fn replace(&mut self, bits: &[u8]) {
        if self.counted {
            let mut wake = false;
            let mut p = self.torrent.progress.lock();
            for (byte, (&old, &new)) in self.bits.iter().zip(bits).enumerate() {
                let mut changed = old ^ new;
                while changed != 0 {
                    let offset = changed.leading_zeros() as usize;
                    let i = byte * 8 + offset;
                    if i < self.torrent.store.layout.count() {
                        wake |= p.availability(self.addr, i, new & (128 >> offset) != 0);
                    }
                    changed &= !(128 >> offset);
                }
            }
            drop(p);
            if wake {
                self.torrent.work.notify_waiters();
            }
        }
        self.bits.copy_from_slice(bits);
        self.traffic.pieces.store(
            piece_count(bits, self.torrent.store.layout.count()),
            Relaxed,
        );
    }

    pub(super) fn dont_have(&mut self, i: usize) {
        let mask = 128 >> (i % 8);
        if self.bits[i / 8] & mask != 0 {
            self.bits[i / 8] &= !mask;
            self.traffic.pieces.fetch_sub(1, Relaxed);
            if self.counted {
                self.torrent
                    .progress
                    .lock()
                    .availability(self.addr, i, false);
            }
        }
    }

    pub(super) fn have(&mut self, i: usize) {
        let mask = 128 >> (i % 8);
        if self.bits[i / 8] & mask == 0 {
            self.bits[i / 8] |= mask;
            self.traffic.pieces.fetch_add(1, Relaxed);
            if self.counted
                && self
                    .torrent
                    .progress
                    .lock()
                    .availability(self.addr, i, true)
            {
                self.torrent.work.notify_waiters();
            }
        }
    }
}

impl Drop for RemotePieces<'_> {
    fn drop(&mut self) {
        if self.counted {
            let empty = vec![0; self.bits.len()];
            self.replace(&empty);
        }
    }
}

#[cfg(test)]
mod seed_tests {
    #[test]
    fn seed_count_ignores_padding() {
        assert_eq!(super::piece_count(&[255, 0x80], 9), 9);
        assert_eq!(super::piece_count(&[255, 0x7f], 9), 8);
        assert_eq!(super::piece_count(&[255], 8), 8);
        assert_eq!(super::piece_count(&[], 0), 0);
    }
}
