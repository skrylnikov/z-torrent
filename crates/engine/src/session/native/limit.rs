use super::{BLOCK, Duration, Instant, Mutex, NonZeroU32};
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::Notify;

// Wake in groups at high rates. Keep enough history to absorb timer rounding,
// without turning a long idle period into a large burst.
const QUANTUM: Duration = Duration::from_millis(4);
const MAX_LAG: Duration = Duration::from_millis(8);

struct Schedule {
    rate: NonZeroU32,
    next: Option<Instant>,
}

impl Schedule {
    fn reserve(&mut self, now: Instant, bytes: usize) -> Option<Instant> {
        let cost = |n: usize| {
            Duration::from_nanos((n as u64 * 1_000_000_000).div_ceil(self.rate.get() as u64))
        };
        let start = self
            .next
            .unwrap_or(now)
            .max(now.checked_sub(MAX_LAG).unwrap_or(now));
        self.next = Some(start + cost(bytes));
        // Only the first block may go out ahead of its budget, even in a batched write.
        let due = start + cost(bytes.saturating_sub(BLOCK));
        (due > now).then(|| due.max(now + QUANTUM))
    }
}

#[derive(Default)]
pub(super) struct Limit {
    // Unlimited transfers check this on every block without locking the schedule.
    rate: AtomicU32,
    schedule: Mutex<Option<Schedule>>,
    changed: Notify,
}

impl Limit {
    pub(super) fn set(&self, rate: Option<NonZeroU32>) {
        let mut schedule = self.schedule.lock();
        if schedule.as_ref().map(|s| s.rate) != rate {
            *schedule = rate.map(|rate| Schedule { rate, next: None });
            self.rate
                .store(rate.map_or(0, NonZeroU32::get), Ordering::Relaxed);
            self.changed.notify_waiters();
        }
    }

    pub(super) fn rate(&self) -> Option<NonZeroU32> {
        NonZeroU32::new(self.rate.load(Ordering::Relaxed))
    }

    pub(super) async fn charge(&self, bytes: usize) {
        loop {
            let (at, changed) = {
                let mut guard = self.schedule.lock();
                let Some(schedule) = guard.as_mut() else {
                    return;
                };
                let Some(at) = schedule.reserve(Instant::now(), bytes) else {
                    return;
                };
                (at, self.changed.notified())
            };
            tokio::select! {
                biased;
                _ = changed => continue,
                _ = tokio::time::sleep_until(at.into()) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schedule(rate: u32) -> Schedule {
        Schedule {
            rate: NonZeroU32::new(rate).unwrap(),
            next: None,
        }
    }

    #[test]
    fn late_wakeups_keep_the_rate_without_a_timer_per_block() {
        for rate in [12_500_000, 62_500_000, 125_000_000] {
            let mut s = schedule(rate);
            let start = Instant::now();
            let mut now = start;
            let mut sleeps = 0;
            let blocks = rate as usize / BLOCK;
            for _ in 0..blocks {
                if let Some(at) = s.reserve(now, BLOCK) {
                    sleeps += 1;
                    now = at + Duration::from_millis(1);
                }
            }
            let ideal = Duration::from_secs_f64((blocks - 1) as f64 * BLOCK as f64 / rate as f64);
            let elapsed = now - start;
            assert!(elapsed >= ideal && elapsed <= ideal + MAX_LAG);
            assert!(sleeps <= 201);
        }
    }

    #[test]
    fn reservations_share_one_budget_and_idle_credit_is_bounded() {
        let mut s = schedule(BLOCK as u32 * 100);
        let now = Instant::now();
        assert_eq!(s.reserve(now, BLOCK), None);
        assert_eq!(s.reserve(now, BLOCK), Some(now + Duration::from_millis(10)));
        assert_eq!(
            s.reserve(now, 3 * BLOCK),
            Some(now + Duration::from_millis(40))
        );
        let later = now + Duration::from_secs(60);
        assert_eq!(s.reserve(later, BLOCK), None);
        assert!(s.reserve(later, BLOCK).is_some());
        assert_eq!(s.next, Some(later + Duration::from_millis(20) - MAX_LAG));
    }

    #[tokio::test]
    async fn changing_limits_releases_sleepers_and_preserves_unchanged_budgets() {
        let limit = Limit::default();
        let slow = NonZeroU32::new(BLOCK as u32);
        limit.set(slow);
        limit.charge(BLOCK).await;
        limit.set(slow);
        let first = limit.charge(BLOCK);
        let second = limit.charge(BLOCK);
        tokio::pin!(first, second);
        assert!(futures::poll!(&mut first).is_pending());
        assert!(futures::poll!(&mut second).is_pending());
        limit.set(NonZeroU32::new(2 * BLOCK as u32));
        assert!(futures::poll!(&mut first).is_ready());
        assert!(futures::poll!(&mut second).is_pending());
        limit.set(None);
        assert!(futures::poll!(&mut second).is_ready());
    }
}
