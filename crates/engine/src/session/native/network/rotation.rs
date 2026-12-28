use super::*;
use std::sync::{Weak, atomic::Ordering::Relaxed};
use torrent::Traffic;

pub(super) const PERIOD: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(super) struct Rotation {
    uniform_rounds: usize,
    samples: HashMap<SocketAddr, (Weak<Traffic>, u64, Option<u64>)>,
}

impl Rotation {
    pub(super) fn review(&mut self, t: &Torrent, limit: usize, fresh: usize) {
        if fresh == 0 {
            self.samples.clear();
            return;
        }
        let p = t.progress.lock();
        // Avoid spending the last few seconds of a download on handshakes.
        let free_bytes = p.picker.free.saturating_mul(t.store.layout.piece) as u64;
        if p.peers.len() < limit
            || p.picker.free < limit
            || p.finished()
            || free_bytes <= t.meter.rates().0.saturating_mul(2 * PERIOD.as_secs())
        {
            self.samples.clear();
            return;
        }
        self.select(&p.peers, t.store.layout.count(), limit, fresh);
    }

    fn select(
        &mut self,
        peers: &HashMap<Endpoint, Arc<Traffic>>,
        pieces: usize,
        limit: usize,
        fresh: usize,
    ) {
        let mut next = HashMap::new();
        let mut measured = Vec::new();
        let mut draining = 0;
        for (&endpoint, peer) in peers {
            let Endpoint::Ip(addr) = endpoint else {
                continue;
            };
            if peer.incoming || peer.pieces.load(Relaxed) != pieces {
                continue;
            }
            if peer.retire.is_cancelled() {
                draining += 1;
                continue;
            }
            let bytes = peer.down.load(Relaxed);
            let current = Arc::downgrade(peer);
            let mut score = None;
            if let Some((prev, earlier, previous)) = self.samples.get(&addr)
                && prev.ptr_eq(&current)
            {
                // Smooth a single slow interval without carrying history across reconnects.
                let recent = bytes.saturating_sub(*earlier);
                let rate = previous.map_or(recent, |prior| prior.midpoint(recent));
                measured.push((rate, recent, peer));
                score = Some(rate);
            }
            next.insert(addr, (current, bytes, score));
        }
        self.samples = next;
        if measured.len() < 2 {
            return;
        }
        measured.sort_unstable_by_key(|&(score, recent, _)| (score, recent));
        let best = measured.last().unwrap().0;
        // Probe at most one eighth of the outbound slots. Even a uniform
        // group can hide faster sources when all seeds are below 2 Mbit/s.
        let slowest = measured[0].0;
        if slowest > 0 && slowest >= best / 2 {
            self.uniform_rounds = self.uniform_rounds.saturating_add(1);
        } else {
            self.uniform_rounds = 0;
        }
        let slots = if self.uniform_rounds > 2 {
            1
        } else {
            (limit / 8).max(1)
        };
        let budget = slots
            .min(fresh)
            .min(measured.len() - 1)
            .saturating_sub(draining);
        let all_slow = measured
            .iter()
            .all(|&(_, recent, _)| recent < PERIOD.as_secs() * SLOW_BPS);
        for (bytes, _, peer) in measured.into_iter().take(budget) {
            if !all_slow && bytes >= best / 2 && bytes >= PERIOD.as_secs() * SLOW_BPS {
                break;
            }
            peer.retire.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(port: u16) -> Endpoint {
        Endpoint::Ip(SocketAddr::from(([127, 0, 0, 1], port)))
    }

    fn seed() -> Arc<Traffic> {
        Arc::new(Traffic {
            pieces: 100.into(),
            ..Default::default()
        })
    }

    #[test]
    fn only_measured_outbound_seeds_can_yield_a_slot() {
        let mut policy = Rotation::default();
        let mut peers: HashMap<_, _> = (1..=5).map(|i| (endpoint(i), seed())).collect();
        Arc::get_mut(peers.get_mut(&endpoint(1)).unwrap())
            .unwrap()
            .incoming = true;
        peers[&endpoint(2)].pieces.store(99, Relaxed);
        policy.select(&peers, 100, 5, 1);
        assert!(peers.values().all(|p| !p.retire.is_cancelled()));
        peers.insert(endpoint(3), seed());
        peers[&endpoint(4)].down.store(3_000_000, Relaxed);
        peers[&endpoint(5)].down.store(100_000, Relaxed);
        policy.select(&peers, 100, 5, 1);
        for i in 1..=5 {
            assert_eq!(peers[&endpoint(i)].retire.is_cancelled(), i == 5);
        }
    }

    #[test]
    fn limits_exploration_and_counts_draining_peers() {
        let mut policy = Rotation::default();
        let peers: HashMap<_, _> = (1..=48).map(|i| (endpoint(i), seed())).collect();
        let retiring = || peers.values().filter(|p| p.retire.is_cancelled()).count();
        policy.select(&peers, 100, 48, 0);
        policy.select(&peers, 100, 48, 2);
        assert_eq!(retiring(), 2);
        policy.select(&peers, 100, 48, 100);
        assert_eq!(retiring(), 6);
        policy.select(&peers, 100, 48, 100);
        assert_eq!(retiring(), 6);
    }

    #[test]
    fn one_stall_does_not_evict_a_fast_seed() {
        let mut policy = Rotation::default();
        let peers: HashMap<_, _> = (1..=2).map(|i| (endpoint(i), seed())).collect();
        policy.select(&peers, 100, 2, 1);
        for _ in 0..2 {
            for peer in peers.values() {
                peer.down.fetch_add(3_000_000, Relaxed);
            }
            policy.select(&peers, 100, 2, 1);
        }
        peers[&endpoint(1)].down.fetch_add(3_000_000, Relaxed);
        policy.select(&peers, 100, 2, 1);
        assert!(!peers[&endpoint(2)].retire.is_cancelled());
        peers[&endpoint(1)].down.fetch_add(3_000_000, Relaxed);
        policy.select(&peers, 100, 2, 1);
        assert!(peers[&endpoint(2)].retire.is_cancelled());
    }

    #[test]
    fn fast_uniform_group_keeps_slots_and_slow_group_backs_off() {
        let mut policy = Rotation::default();
        let peers: HashMap<_, _> = (1..=48).map(|i| (endpoint(i), seed())).collect();
        policy.select(&peers, 100, 48, 48);
        for bytes in [3_000_000, 3_000_000, 375_000] {
            for peer in peers.values() {
                peer.down.fetch_add(bytes, Relaxed);
            }
            policy.select(&peers, 100, 48, 48);
            assert_eq!(
                peers.values().filter(|p| p.retire.is_cancelled()).count(),
                usize::from(bytes == 375_000)
            );
        }
    }
}
