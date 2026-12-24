//! Benchmark policy. Sample full, contiguous 1 MiB jobs for one torrent.
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

pub(super) const MIN_SIZE: usize = 2 << 30;
const WINDOW: u8 = 64;
const SLOW: Duration = Duration::from_millis(64);
const HOLD: u8 = 6;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
enum Phase {
    #[default]
    Baseline,
    Trial(Duration),
    Hold {
        enabled: bool,
        windows: u8,
    },
}

#[derive(Default)]
pub(super) struct Selector {
    phase: Phase,
    start: Option<Instant>,
    jobs: u8,
}

impl Selector {
    pub fn enabled(&mut self, now: Instant) -> bool {
        let elapsed = now.duration_since(*self.start.get_or_insert(now));
        if elapsed >= SLOW || self.jobs == WINDOW {
            self.phase = if elapsed >= SLOW {
                Phase::Baseline
            } else {
                match self.phase {
                    Phase::Baseline => Phase::Trial(elapsed),
                    Phase::Trial(reference) => Phase::Hold {
                        enabled: !reference.is_zero() && elapsed * 100 <= reference * 95,
                        windows: HOLD,
                    },
                    Phase::Hold { windows: 1, .. } => Phase::Baseline,
                    Phase::Hold { enabled, windows } => Phase::Hold {
                        enabled,
                        windows: windows - 1,
                    },
                }
            };
            self.start = Some(now);
            self.jobs = 0;
        }
        self.jobs += 1;
        match self.phase {
            Phase::Baseline => false,
            Phase::Trial(_) => {
                TRIAL_JOBS.fetch_add(1, Relaxed);
                true
            }
            Phase::Hold { enabled, .. } => enabled,
        }
    }
}

static TRIAL_JOBS: AtomicU64 = AtomicU64::new(0);
static PREHASHED: AtomicU64 = AtomicU64::new(0);

pub(super) fn record(bytes: usize) {
    PREHASHED.fetch_add(bytes as u64, Relaxed);
}

#[unsafe(no_mangle)]
extern "C" fn zt_bench_prehashed() -> u64 {
    PREHASHED.load(Relaxed)
}

#[unsafe(no_mangle)]
extern "C" fn zt_bench_trial_jobs() -> u64 {
    TRIAL_JOBS.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(policy: &mut Selector, start: Instant, expected: bool) {
        for _ in 0..WINDOW {
            assert_eq!(policy.enabled(start), expected);
        }
    }

    #[test]
    fn requires_a_material_gain_and_rechecks_after_six_windows() {
        for (trial_ms, enabled) in [(18, true), (19, true), (20, false), (24, false)] {
            let mut policy = Selector::default();
            let mut now = Instant::now();
            window(&mut policy, now, false);
            now += Duration::from_millis(20);
            window(&mut policy, now, true);
            now += Duration::from_millis(trial_ms);
            for _ in 0..HOLD {
                window(&mut policy, now, enabled);
                now += Duration::from_millis(17);
            }
            window(&mut policy, now, false);
            assert!(policy.enabled(now + Duration::from_millis(20)));
        }
    }

    #[test]
    fn slow_transfers_and_pauses_reset_the_trial() {
        let mut policy = Selector::default();
        let now = Instant::now();
        window(&mut policy, now, false);
        window(&mut policy, now + SLOW, false);
        assert!(policy.enabled(now + SLOW + Duration::from_millis(16)));
        assert!(!policy.enabled(now + 3 * SLOW));
        assert_eq!(policy.phase, Phase::Baseline);
    }
}
