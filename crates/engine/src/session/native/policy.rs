use super::*;

/// Per-torrent seeding rules. None disables a limit. Idle time is in minutes.
#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, Deserialize)]
pub struct SeedLimits {
    pub ratio: Option<f64>,
    pub idle: Option<u32>,
}

impl SeedLimits {
    pub fn validate(self) -> Result<()> {
        ensure!(
            self.ratio.is_none_or(|r| r.is_finite() && r >= 0.),
            "invalid seed ratio"
        );
        ensure!(self.idle != Some(0), "seed idle limit must be positive");
        Ok(())
    }
}

#[derive(Default, Clone, serde::Serialize, Deserialize)]
pub(super) struct Policy {
    pub limits: SeedLimits,
    pub rank: i64,
    pub seeded: u64,
    #[serde(skip)]
    since: Option<Instant>,
    idle: u64,
    #[serde(skip)]
    pub uploaded: u64,
    #[serde(skip)]
    pub queued: bool,
}

impl Policy {
    pub fn snapshot(&self) -> Self {
        let mut policy = self.clone();
        if let Some(start) = policy.since.take() {
            let elapsed = start.elapsed().as_secs();
            policy.seeded += elapsed;
            policy.idle += elapsed;
        }
        policy
    }

    pub fn running(&mut self, running: bool) {
        *self = self.snapshot();
        if running && self.limits == SeedLimits::default() {
            self.since = Some(Instant::now());
        }
    }

    fn tick(&mut self, received: u64, sent: u64) -> bool {
        self.seeded += 1;
        self.idle = if sent != self.uploaded {
            0
        } else {
            self.idle + 1
        };
        self.uploaded = sent;
        self.limits
            .ratio
            .is_some_and(|ratio| sent as f64 >= ratio * received as f64)
            || self
                .limits
                .idle
                .is_some_and(|minutes| self.idle >= u64::from(minutes) * 60)
    }
}

impl Native {
    pub(super) fn ordered(&self, balancing: bool) -> Vec<Arc<Torrent>> {
        let mut jobs: Vec<_> = {
            let all = self.torrents.lock();
            let mut work: Vec<_> = all.scheduled.iter().map(|id| all[id].clone()).collect();
            if balancing {
                work.extend(
                    self.busy_seeds
                        .lock()
                        .difference(&all.scheduled)
                        .filter_map(|id| all.get(id).cloned()),
                );
            }
            work
        };
        if balancing {
            jobs.retain(|t| {
                let mut p = t.progress.lock();
                if p.finished() && p.peers.is_empty() {
                    if t.store.read_only {
                        self.busy_seeds.lock().remove(&t.id);
                    }
                    let grant = p.budget.target.min(self.session_peer_limit);
                    if p.budget.grant != grant {
                        p.budget.grant = grant;
                        t.work.notify_waiters();
                    }
                    return false;
                }
                true
            });
        } else if self.download_slots.load(Ordering::Relaxed) == 0 {
            return jobs;
        }
        jobs.sort_by_cached_key(|t| (t.progress.lock().policy.rank, t.id));
        jobs
    }

    // Called with mutations held. Paused and seeding torrents never occupy slots.
    pub(super) fn schedule(self: &Arc<Self>, tick: bool) -> Result<()> {
        let slots = self.download_slots.load(Ordering::Relaxed);
        let mut running = 0;
        for t in self.ordered(false) {
            let mut p = t.progress.lock();
            if p.active.is_none() && !p.policy.queued {
                continue;
            }
            let done = p.finished();
            let mut save = false;
            if tick && done && p.active.is_some() {
                #[cfg(feature = "sqlite")]
                let [received, sent] = t.totals();
                #[cfg(not(feature = "sqlite"))]
                let (received, sent) = (
                    t.received.load(Ordering::Relaxed),
                    t.uploaded.load(Ordering::Relaxed),
                );
                let size = if received == 0 {
                    t.store.layout.size as u64
                } else {
                    received
                };
                if p.policy.tick(size, sent) {
                    if let Some(token) = p.active.take() {
                        token.cancel()
                    }
                    drop(p);
                    t.notify_state_change();
                    self.events
                        .push(t.id, "paused", json!({"reason":"seed-limit"}));
                    self.save(&t, false)?;
                    continue;
                }
                save = p.policy.seeded % 15 == 0 && p.policy.limits != SeedLimits::default();
            }
            if !done && p.error.is_none() {
                running += 1
            }
            let wait = !done && p.error.is_none() && slots != 0 && running > slots;
            if p.policy.queued != wait {
                p.policy.queued = wait;
                if wait {
                    if let Some(token) = p.active.take() {
                        token.cancel()
                    }
                } else {
                    p.active = Some(t.removed.child_token());
                }
                drop(p);
                t.notify_state_change();
                if !wait {
                    self.launch(&t)
                }
            } else {
                drop(p)
            }
            if save {
                self.save(&t, false)?
            }
        }
        Ok(())
    }

    pub(super) fn monitor(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut network = recovery::Monitor::new();
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Some(session) = weak.upgrade() else { break };
                network.poll(&session);
                let Ok(_guard) = session.mutation().await else {
                    break;
                };
                if let Err(e) = session.schedule(true) {
                    eprintln!("queue update: {e}")
                }
                session.balance_peers();
                session.seed_files.expire();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_resets_and_ratio_stops_at_boundary() {
        let mut p = Policy::default();
        p.limits.idle = Some(1);
        for _ in 0..59 {
            assert!(!p.tick(100, 0))
        }
        assert!(!p.tick(100, 1));
        for _ in 0..59 {
            assert!(!p.tick(100, 1))
        }
        assert!(p.tick(100, 1));
        p.limits = SeedLimits {
            ratio: Some(1.5),
            idle: None,
        };
        assert!(!p.tick(100, 149));
        assert!(p.tick(100, 150));
    }
}
