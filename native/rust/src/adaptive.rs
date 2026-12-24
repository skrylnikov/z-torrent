use std::time::{Duration, Instant};

// Estimated fractions of one core spent verifying the incoming stream. Separate
// thresholds keep a connection near a boundary from repeatedly starting threads.
const GROW: [f64; 3] = [0.20, 0.65, 1.30];
const SHRINK: [f64; 3] = [0.10, 0.40, 0.95];
const SAMPLE_BYTES: usize = 2 * 1024 * 1024;
const INITIAL_TIME: Duration = Duration::from_millis(32);
const BUSY_TIME: Duration = Duration::from_millis(4);
const SAMPLE_TIME: Duration = Duration::from_millis(64);
const QUIET_TIME: Duration = Duration::from_millis(250);

pub struct Adaptive {
    start: Instant,
    quiet: Duration,
    bytes: usize,
    checking: Duration,
    limit: usize,
}

impl Adaptive {
    pub fn new(start: Instant, limit: usize) -> Self {
        Self {
            start,
            quiet: Duration::ZERO,
            bytes: 0,
            checking: Duration::ZERO,
            limit: limit.min(GROW.len()),
        }
    }

    pub fn record(&mut self, bytes: usize, checking: Duration) {
        self.bytes += bytes;
        self.checking += checking;
    }

    pub fn enabled(&self) -> bool {
        self.limit > 0
    }

    pub fn cap(&mut self, active: usize) {
        self.limit = self.limit.min(active);
    }

    pub fn target(&mut self, now: Instant, active: usize) -> usize {
        let elapsed = now.duration_since(self.start);
        if (self.bytes < SAMPLE_BYTES && elapsed < SAMPLE_TIME) || elapsed.is_zero() {
            return active;
        }
        let load = self.checking.as_secs_f64() / elapsed.as_secs_f64();
        // A rate-limited peer may send an initial burst. Shorten the observation
        // only if hashing already occupies most of the receiving thread.
        if active == 0 && (elapsed < BUSY_TIME || (elapsed < INITIAL_TIME && load < 0.55)) {
            return 0;
        }
        self.reset(now);
        let grow = GROW
            .partition_point(|&threshold| load >= threshold)
            .min(self.limit);
        let keep = SHRINK.partition_point(|&threshold| load >= threshold);
        if keep < active {
            self.quiet += elapsed;
            if self.quiet >= QUIET_TIME {
                self.quiet = Duration::ZERO;
                return keep;
            }
        } else {
            self.quiet = Duration::ZERO;
        }
        active.max(grow)
    }

    pub fn reset(&mut self, now: Instant) {
        self.start = now;
        self.bytes = 0;
        self.checking = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(control: &mut Adaptive, active: usize, window_ms: u64, added_ms: u64) -> usize {
        control.record(SAMPLE_BYTES, Duration::from_millis(added_ms));
        control.target(control.start + Duration::from_millis(window_ms), active)
    }

    #[test]
    fn ignores_initial_burst_and_slow_flow() {
        let mut control = Adaptive::new(Instant::now(), 3);
        assert_eq!(sample(&mut control, 0, 2, 2), 0);
        assert_eq!(sample(&mut control, 0, 12, 4), 0);
        assert_eq!(sample(&mut control, 0, 80, 1), 0);
        assert_eq!(sample(&mut control, 0, 100, 8), 0);
    }

    #[test]
    fn adjusts_with_hysteresis_and_restarts_after_a_pause() {
        let mut control = Adaptive::new(Instant::now(), 8);
        assert_eq!(sample(&mut control, 0, 40, 12), 1);
        assert_eq!(sample(&mut control, 1, 20, 16), 2);
        assert_eq!(sample(&mut control, 2, 20, 35), 3);
        assert_eq!(sample(&mut control, 3, 200, 1), 3);
        assert_eq!(sample(&mut control, 3, 100, 110), 3);
        assert_eq!(sample(&mut control, 3, 150, 2), 3);
        assert_eq!(sample(&mut control, 3, 100, 1), 0);
        assert_eq!(sample(&mut control, 0, 30, 21), 2);
        assert_eq!(sample(&mut control, 2, 300, 65), 1);
    }

    #[test]
    fn honors_available_cores_and_failed_spawns() {
        let mut control = Adaptive::new(Instant::now(), 1);
        assert_eq!(sample(&mut control, 0, 20, 18), 1);
        assert_eq!(sample(&mut control, 1, 20, 19), 1);
        control.cap(0);
        assert!(!control.enabled());
        assert_eq!(sample(&mut control, 0, 20, 18), 0);
    }

    #[test]
    fn accelerates_busy_streams_but_ignores_short_samples() {
        let start = Instant::now();
        let mut control = Adaptive::new(start, 3);
        control.record(262144, Duration::from_millis(4));
        assert_eq!(control.target(start + Duration::from_millis(5), 0), 0);
        assert_eq!(sample(&mut control, 0, 8, 2), 2);
    }
}
