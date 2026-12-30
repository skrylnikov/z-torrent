//! Per-torrent probes and weighted sharing of the session's connection slots.
use super::*;
use std::sync::atomic::Ordering::Relaxed;

const STEPS: [usize; 4] = [48, 64, 96, 128];

enum Probe {
    Grow { from: usize, rate: u64 },
    Trim { from: usize, rate: u64 },
}

pub(super) struct Budget {
    pub grant: usize,
    pub target: usize,
    probe: Option<Probe>,
    delay: u8,
}

impl Budget {
    pub fn new(fixed: Option<usize>, session_limit: usize) -> Self {
        let target = fixed.unwrap_or(STEPS[0]);
        Self {
            grant: target.min(session_limit),
            target,
            probe: None,
            // The first session tick may include discovery and handshakes.
            // Compare full rate windows unless the early probe already fired.
            delay: 1,
        }
    }

    // A probe rollback can wait for outstanding replies. Rotation and
    // session contention need the slot for a different connection.
    pub fn can_drain(&self, live: usize) -> bool {
        self.grant == self.target && live > self.grant
    }

    fn grow(&mut self, target: usize, rate: u64) {
        self.probe = Some(Probe::Grow {
            from: self.target,
            rate,
        });
        self.target = target;
        self.delay = 1;
    }

    fn sample(&mut self, rate: u64, full: bool, more: bool, saturated: bool) {
        if self.grant < self.target {
            self.probe = None;
            return;
        }
        if self.delay > 0 {
            self.delay -= 1;
            return;
        }
        let step = STEPS.iter().position(|&n| n == self.target).unwrap();
        match self.probe.take() {
            Some(Probe::Grow { from, rate: before }) => {
                if rate < before + before / 12 {
                    self.target = from;
                    self.delay = 15;
                    return;
                }
                // A jump skipped the intermediate cohorts. Test the cheaper
                // one with the strongest peers retained after the ramp.
                if self.target > STEPS[1] && from == STEPS[0] && !saturated && full && more {
                    self.probe = Some(Probe::Trim {
                        from: self.target,
                        rate,
                    });
                    self.target = STEPS[step - 1];
                    self.delay = 1;
                    return;
                }
            }
            Some(Probe::Trim { from, rate: before }) if !saturated => {
                if rate < before - before / 20 {
                    self.target = from;
                }
                self.delay = 15;
                return;
            }
            _ => {}
        }
        if saturated && step > 0 {
            self.target = STEPS[step - 1];
            self.delay = 2;
            return;
        }
        if saturated || !full || !more || rate == 0 {
            return;
        }
        if let Some(&next) = STEPS.get(step + 1) {
            self.grow(next, rate);
        }
    }
}

fn startup_target(rate: u64, candidates: usize, free: usize, contributors: usize) -> usize {
    // At most 3 Mbit/s per contributing peer. Require broad participation
    // so one fast seed and many idle sockets cannot trigger a burst.
    if contributors < STEPS[0] * 5 / 6 || rate > contributors as u64 * 375_000 {
        return STEPS[0];
    }
    let available = candidates.min(STEPS[0].saturating_add(free));
    STEPS
        .iter()
        .copied()
        .rev()
        .find(|&n| n <= available)
        .unwrap_or(STEPS[0])
}

struct Demand {
    wanted: usize,
    playback: bool,
    grant: usize,
}

fn share(jobs: &mut [Demand], mut left: usize) {
    // Serve one slot per job before giving active readers a second turn.
    while left > 0 {
        let before = left;
        for playback in [true, false, true] {
            for job in &mut *jobs {
                if job.grant < job.wanted && job.playback == playback {
                    job.grant += 1;
                    left -= 1;
                    if left == 0 {
                        return;
                    }
                }
            }
        }
        if before == left {
            break;
        }
    }
}

impl Native {
    // One early check per download. Only use unallocated session slots.
    pub(super) fn try_fast_start(&self, t: &Torrent, known: usize) {
        if self.peer_limit.is_some() || self.down.rate().is_some() || known < STEPS[2] {
            return;
        }
        let mut p = t.progress.lock();
        if p.budget.target != STEPS[0]
            || p.budget.grant != STEPS[0]
            || p.peers.len() != STEPS[0]
            || p.finished()
            || p.error.is_some()
            || !p.picker.reads.is_empty()
            || p.picker.ahead.range().is_some()
        {
            return;
        }
        let contributors = p
            .peers
            .values()
            .filter(|peer| peer.down.load(Relaxed) >= 2 * BLOCK as u64)
            .count();
        // The first half-second occupies half the meter's one-second window.
        let rate = t.meter.rates().0 * 2;
        let available = STEPS[0] + self.peer_slots.available_permits();
        let target = startup_target(rate, known.min(available), p.picker.free, contributors);
        if target >= STEPS[2] && rate > 0 {
            p.budget.grow(target, rate);
            p.budget.grant = p.budget.target;
        }
    }

    pub(super) fn balance_peers(&self) {
        let mut jobs = Vec::new();
        let mut demand = Vec::new();
        let cap = self.down.rate();
        for t in self.ordered(true) {
            let mut p = t.progress.lock();
            if p.active.is_none() || p.error.is_some() {
                p.budget = Budget::new(self.peer_limit, self.session_peer_limit);
                continue;
            }
            let live = p.peers.len();
            let known = t.candidates.load(Relaxed);
            let seed = p.finished();
            let playback =
                !seed && (!p.picker.reads.is_empty() || p.picker.ahead.range().is_some());
            if self.peer_limit.is_none() && !seed {
                let rate = t.meter.rates().0;
                let full = live >= p.budget.target;
                let more = known > p.budget.target && p.picker.free > 0;
                let saturated = cap.is_some_and(|bps| rate >= u64::from(bps.get()) * 9 / 10)
                    || (playback
                        && p.picker
                            .ahead
                            .rate()
                            .is_some_and(|bps| rate >= u64::from(bps)));
                p.budget.sample(rate, full, more, saturated);
            }
            let candidates = if seed {
                // Discovered addresses may be stale. Only live peers compete for a seed's grant.
                0
            } else if self.web.is_some() {
                known + t.store.layout.web_seeds.len().min(2)
            } else {
                known
            };
            let wanted = p.budget.target.min(live.max(candidates));
            demand.push(Demand {
                wanted,
                playback,
                grant: 0,
            });
            drop(p);
            jobs.push(t);
        }
        let contested = demand.iter().map(|d| d.wanted).sum::<usize>() > self.session_peer_limit;
        if contested {
            share(&mut demand, self.session_peer_limit);
        }
        for (t, job) in jobs.into_iter().zip(demand) {
            let mut p = t.progress.lock();
            let grant = if contested && job.wanted > 0 {
                job.grant
            } else {
                p.budget.target.min(self.session_peer_limit)
            };
            let changed = grant != p.budget.grant;
            p.budget.grant = grant;
            if p.peers.len() > grant {
                // Yield idle and low-contributing seeds first. Web requests
                // release their own slots when their current piece finishes.
                let mut peers: Vec<_> = p
                    .peers
                    .iter()
                    .filter(|(addr, peer)| {
                        !matches!(addr, network::Endpoint::Web(_)) && !peer.retire.is_cancelled()
                    })
                    .collect();
                if peers.len() > grant {
                    let local = self.peer_addresses(&t);
                    peers.sort_unstable_by_key(|(addr, peer)| {
                        (
                            peer.pieces.load(Relaxed) < t.store.layout.count(),
                            peer.down
                                .load(Relaxed)
                                .saturating_add(peer.up.load(Relaxed)),
                            match addr {
                                network::Endpoint::Ip(ip) => network::priority::rank(local, *ip),
                                _ => u32::MAX / 2,
                            },
                        )
                    });
                    for (_, peer) in &peers[..peers.len() - grant] {
                        peer.retire.cancel();
                    }
                }
            }
            drop(p);
            if changed {
                t.work.notify_waiters();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tick(b: &mut Budget, rate: u64) -> usize {
        b.sample(rate, true, true, false);
        b.grant = b.target;
        b.target
    }

    #[test]
    fn burst_requires_slow_contributors_and_spare_work() {
        assert_eq!(startup_target(6_000_000, 500, 300, 48), 128);
        assert_eq!(startup_target(6_000_000, 100, 300, 48), 96);
        assert_eq!(startup_target(6_000_000, 200, 50, 48), 96);
        assert_eq!(startup_target(6_000_000, 200, 1, 48), 48);
        assert_eq!(startup_target(6_000_000, 200, 300, 1), 48);
        assert_eq!(startup_target(6_000_000, 200, 300, 39), 48);
        assert_eq!(startup_target(6_000_000, 200, 300, 40), 128);
        assert_eq!(startup_target(30_000_000, 200, 300, 48), 48);
    }

    #[test]
    fn burst_rolls_back_to_original_grant_if_no_gain() {
        let mut b = Budget::new(None, 256);
        b.grow(128, 100);
        assert_eq!(b.target, 128);
        b.grant = 128;
        tick(&mut b, 100);
        assert_eq!(tick(&mut b, 105), 48);
    }

    #[test]
    fn trim_keeps_the_smaller_group_only_if_speed_holds() {
        for (rate, expected) in [(190, 96), (180, 128)] {
            let mut b = Budget::new(None, 256);
            b.grow(128, 100);
            b.grant = 128;
            assert_eq!(tick(&mut b, 160), 128);
            assert_eq!(tick(&mut b, 200), 96);
            assert_eq!(tick(&mut b, 190), 96);
            assert_eq!(tick(&mut b, rate), expected);
        }
    }

    #[test]
    fn only_a_local_reduction_can_wait_for_first_payload() {
        let mut b = Budget::new(None, 256);
        assert!(b.can_drain(64));
        assert!(!b.can_drain(48));
        b.grant = 32;
        assert!(!b.can_drain(64));
    }

    #[test]
    fn partial_startup_sample_does_not_inflate_probe_gain() {
        let mut b = Budget::new(None, 256);
        assert_eq!(tick(&mut b, 70), 48);
        assert_eq!(tick(&mut b, 100), 64);
        assert_eq!(tick(&mut b, 100), 64);
        assert_eq!(tick(&mut b, 100), 48);
    }

    #[test]
    fn growth_requires_gain_and_backs_off_on_plateau() {
        let mut b = Budget::new(None, 256);
        for (rate, expected) in [
            (75, 48),
            (100, 64),
            (105, 64),
            (125, 96),
            (130, 96),
            (150, 128),
            (150, 128),
            (153, 96),
        ] {
            assert_eq!(tick(&mut b, rate), expected);
        }
        for _ in 0..15 {
            assert_eq!(tick(&mut b, 155), 96);
        }
        assert_eq!(tick(&mut b, 155), 128);
    }

    #[test]
    fn respect_saturation_and_shared_grants() {
        assert_eq!(Budget::new(Some(80), 12).grant, 12);
        let mut b = Budget::new(None, 256);
        b.sample(100, false, true, false);
        b.sample(100, true, false, false);
        assert_eq!(b.target, 48);
        tick(&mut b, 100);
        b.grant = 32;
        b.sample(50, true, true, false);
        assert_eq!(b.target, 64);
        b.grant = 64;
        for _ in 0..2 {
            b.sample(120, true, true, true);
        }
        assert_eq!(b.target, 48);
    }

    #[test]
    fn single_slot_goes_to_reader() {
        let mut jobs = [false, true].map(|playback| Demand {
            wanted: 2,
            playback,
            grant: 0,
        });
        share(&mut jobs, 1);
        assert_eq!(jobs.map(|job| job.grant), [0, 1]);
    }

    #[test]
    fn share_redistributes_spare_slots() {
        let mut jobs = [(1, false), (48, false), (48, true)].map(|(wanted, playback)| Demand {
            wanted,
            playback,
            grant: 0,
        });
        share(&mut jobs, 10);
        assert_eq!(jobs.map(|job| job.grant), [1, 3, 6]);
    }
}
