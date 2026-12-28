use super::*;

const TTL: Duration = Duration::from_secs(600);
const COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Default)]
struct History {
    handshake: Option<Duration>,
    bps: Option<u64>,
    failures: u8,
}

#[derive(Clone, Copy)]
pub(in crate::session::native) struct Route {
    paths: [History; 2],
    pub(super) learned: Instant,
    last_probe: Option<Instant>,
    last: bool,
}

impl Route {
    pub(super) fn new() -> Self {
        Self {
            paths: Default::default(),
            learned: Instant::now(),
            last_probe: None,
            last: false,
        }
    }

    pub(super) fn handshake(&mut self, utp: bool, elapsed: Duration) {
        if self.learned.elapsed() >= TTL {
            *self = Self::new();
        }
        self.learned = Instant::now();
        self.last = utp;
        let path = &mut self.paths[usize::from(utp)];
        path.handshake = Some(path.handshake.map_or(elapsed, |old| (old + elapsed) / 2));
        path.failures = path.failures.saturating_sub(1);
    }

    pub(super) fn failed(&mut self, utp: bool) {
        let path = &mut self.paths[usize::from(utp)];
        path.failures = (path.failures + 1).min(4);
    }

    pub(super) fn preference(self) -> Option<(bool, Duration)> {
        if self.learned.elapsed() >= TTL {
            return None;
        }
        let [tcp, utp] = self.paths;
        // Estimate time for 256 KiB. An unmeasured link beats a known stall.
        let cost = |p: History| {
            let payload = if tcp.bps.is_some() || utp.bps.is_some() {
                Duration::from_secs_f64(
                    ((256 << 10) as f64 / p.bps.unwrap_or(SLOW_BPS).max(1) as f64).min(8.0),
                )
            } else {
                Duration::ZERO
            };
            p.handshake.unwrap_or(HEAD_START)
                + payload
                + Duration::from_secs(2 * u64::from(p.failures))
        };
        let first = match (tcp.handshake, utp.handshake) {
            (None, _) => utp.failures <= tcp.failures,
            (_, None) => tcp.failures > utp.failures,
            _ if cost(tcp) == cost(utp) => self.last,
            _ => cost(utp) < cost(tcp),
        };
        let delay = self.paths[usize::from(first)]
            .handshake
            .unwrap_or(HEAD_START);
        Some((
            first,
            (delay * 2).clamp(Duration::from_millis(100), HEAD_START),
        ))
    }

    fn sample(&mut self, utp: bool, bps: u64, slow: &mut bool) -> bool {
        self.learned = Instant::now();
        let path = &mut self.paths[usize::from(utp)];
        let degraded =
            bps == 0 || (bps < SLOW_BPS && path.bps.is_some_and(|prior| bps < prior / 3));
        let sustained = degraded && *slow;
        *slow = degraded;
        if !degraded || sustained {
            path.bps = Some(path.bps.map_or(bps, |old| old.midpoint(bps)));
        }
        if !degraded {
            path.failures = 0;
        }
        if !sustained || self.last_probe.is_some_and(|at| at.elapsed() < COOLDOWN) {
            return false;
        }
        self.last_probe = Some(self.learned);
        path.bps = Some(bps);
        true
    }
}

impl Native {
    // Keep serving the original connection until the alternate handshake succeeds.
    pub(super) async fn alternate(
        &self,
        job: &Torrent,
        addr: SocketAddr,
        hash: Id20,
        utp: bool,
    ) -> Link {
        let mut previous = 0;
        let mut slow = false;
        loop {
            let start = Instant::now();
            tokio::time::sleep(rotation::PERIOD).await;
            let (total, waiting) = {
                let p = job.progress.lock();
                let Some(peer) = p.peers.get(&Endpoint::Ip(addr)) else {
                    continue;
                };
                (
                    peer.down.load(Ordering::Relaxed),
                    peer.waiting.load(Ordering::Relaxed)
                        && !peer.retire.is_cancelled()
                        && !p.finished(),
                )
            };
            let bytes = total.saturating_sub(previous);
            previous = total;
            if !waiting || self.down.rate().is_some() {
                slow = false;
                continue;
            }
            let bps = (bytes as f64 / start.elapsed().as_secs_f64()) as u64;
            let probe = self
                .routes
                .lock()
                .get_mut(&addr)
                .is_some_and(|r| r.sample(utp, bps, &mut slow));
            if !probe {
                continue;
            }
            let upgrade = job.store.layout.other_swarm().filter(|h| *h != hash);
            if let Ok(link) = self.dial(addr, hash, upgrade, Some(job), Some(!utp)).await {
                let p = job.progress.lock();
                if self.down.rate().is_none()
                    && !p.finished()
                    && p.peers.get(&Endpoint::Ip(addr)).is_some_and(|peer| {
                        peer.waiting.load(Ordering::Relaxed)
                            && !peer.retire.is_cancelled()
                            && peer.down.load(Ordering::Relaxed) == total
                    })
                {
                    return link;
                }
            }
            slow = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn learns_speed_and_failures_without_flipping_on_one_slow_window() {
        let mut r = Route::new();
        r.handshake(false, Duration::from_millis(10));
        r.handshake(true, Duration::from_millis(80));
        assert!(!r.preference().unwrap().0);
        let mut slow = false;
        assert!(!r.sample(false, 300_000, &mut slow));
        assert!(!r.sample(true, 3_000_000, &mut slow));
        assert!(r.preference().unwrap().0);
        r.failed(true);
        assert!(!r.preference().unwrap().0);
        assert!(!r.sample(true, 3_000_000, &mut slow));
        assert!(!r.sample(true, 0, &mut slow));
        assert!(r.preference().unwrap().0);
        assert!(!r.sample(true, 3_000_000, &mut slow));
        assert!(!r.sample(true, 50_000, &mut slow));
        assert!(r.sample(true, 50_000, &mut slow));
        assert!(!r.preference().unwrap().0);
        assert!(!r.sample(false, 0, &mut slow));
        assert!(!r.sample(false, 0, &mut slow));
    }
}
