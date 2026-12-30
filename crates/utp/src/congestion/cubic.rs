// Modified by Z-Torrent from librqbit-utp 0.7.0.
use std::time::{Duration, Instant};

use crate::rtte::RttEstimator;

use super::CongestionController;

// Constants for the Cubic congestion control algorithm.
// See RFC 8312.
const BETA_CUBIC: f64 = 0.7;
const C: f64 = 0.4;
const FAST_START_SEGMENTS: f64 = 10.;

#[derive(Clone, Copy)]
pub struct Cubic {
    // All wnd units are in mss, as per CUBIC
    cwnd: f64,
    ssthresh: f64,

    k: f64, // CUBIC: time required to get to w_max
    w_max: f64,
    w_max_last: f64, // fast convergence https://datatracker.ietf.org/doc/html/rfc8312#section-4.6

    mss: usize,
    last_congestion_event: Instant,
    startup_min_rtt: Option<Duration>,

    // Remote window. Limits the window size
    rwnd: f64,
}

impl core::fmt::Debug for Cubic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "cwnd={},cwnd_mss={:.2},sshthresh_mss:{:.2}:w_max:{:.2},mss:{}",
            self.window(),
            self.cwnd,
            self.ssthresh,
            self.w_max,
            self.mss
        )
    }
}

impl PartialEq for Cubic {
    fn eq(&self, other: &Self) -> bool {
        self.cwnd == other.cwnd && self.ssthresh == other.ssthresh
    }
}

impl Cubic {
    fn increase(&mut self, now: Instant, len: usize, rtte: &RttEstimator) {
        if len == 0 {
            return;
        }

        if self.cwnd >= self.rwnd {
            return;
        }

        let rtt = rtte.roundtrip_time();
        let queued = self.startup_min_rtt.as_mut().is_some_and(|base| {
            *base = (*base).min(rtt);
            rtt > *base + (*base / 4).max(Duration::from_millis(20))
        });
        let acked = len as f64 / self.mss as f64;
        if self.cwnd < self.ssthresh {
            // Fall back to one segment per RTT while the path is building a queue.
            self.cwnd += if queued {
                acked / self.cwnd.max(1.)
            } else {
                acked
            };
        } else {
            // During congestion avoidance, window is computed using CUBIC.
            let t = now - self.last_congestion_event;
            let w_cubic_v = w_cubic(t, self.k, self.w_max);
            let w_est_v = w_est(t, rtt, self.w_max);

            let previous = self.cwnd;
            if w_cubic_v < w_est_v {
                // TCP friendly region
                self.cwnd = w_est_v;
            } else {
                // Concave and convex regions
                self.cwnd += (w_cubic(t + rtt, self.k, self.w_max) - self.cwnd) / self.cwnd;
            }
            if self.startup_min_rtt.is_some() {
                // At low delay, allow one segment of additive growth per window
                // acknowledged. A cumulative ACK can earn at most one segment.
                let credit = if queued {
                    0.
                } else {
                    (acked / previous).min(1.)
                };
                self.cwnd = self.cwnd.max(previous + credit);
            }
        }
        self.cwnd = self.cwnd.min(self.rwnd).max(2.);
    }

    pub fn new(now: Instant, mss: usize, fast_start: bool) -> Cubic {
        Cubic {
            cwnd: if fast_start { FAST_START_SEGMENTS } else { 2. },
            ssthresh: f64::INFINITY,

            k: 0.,
            w_max: 0.,
            w_max_last: 0.,
            last_congestion_event: now,
            startup_min_rtt: fast_start.then_some(Duration::MAX),

            rwnd: 0.,
            mss,
        }
    }
}

impl CongestionController for Cubic {
    fn window(&self) -> usize {
        (self.cwnd.max(2.).min(self.rwnd) * self.mss as f64) as usize
    }

    fn sshthresh(&self) -> usize {
        (self.ssthresh * self.mss as f64) as usize
    }

    fn on_retransmission_timeout(&mut self, _now: Instant) {
        self.startup_min_rtt = None;
        // CUBIC https://datatracker.ietf.org/doc/html/rfc8312#section-4.7
        self.ssthresh = (self.cwnd * BETA_CUBIC).max(2.);
        self.w_max = self.cwnd;
        self.cwnd = 1.
    }

    fn on_enter_recovery(&mut self, now: Instant) {
        self.w_max = self.cwnd;
        self.cwnd *= BETA_CUBIC;
        self.ssthresh = self.cwnd.max(2.);
        // Only help a loss that cut the window below its initial size.
        if self.ssthresh >= FAST_START_SEGMENTS {
            self.startup_min_rtt = None;
        }

        self.last_congestion_event = now;

        // Fast convergence https://datatracker.ietf.org/doc/html/rfc8312#section-4.6
        if self.w_max < self.w_max_last {
            self.w_max_last = self.w_max;
            self.w_max *= (1. + BETA_CUBIC) / 2.;
        } else {
            self.w_max_last = self.w_max;
        }

        self.k = calc_k(self.w_max);
    }

    fn on_recovered(&mut self, new_cwnd_bytes: usize, new_sshthresh: usize) {
        let rec_cwnd = new_cwnd_bytes as f64 / self.mss as f64;
        self.cwnd = rec_cwnd.min(self.rwnd).max(2.);
        self.ssthresh = new_sshthresh as f64 / self.mss as f64;
    }

    fn on_ack(&mut self, ack: super::Ack, rtte: &RttEstimator) {
        self.increase(ack.now, ack.cumulative, rtte);
    }

    fn set_remote_window(&mut self, win: usize) {
        self.rwnd = win as f64 / self.mss as f64
    }

    fn smss(&self) -> usize {
        self.mss
    }

    // TODO: keep calculations in bytes not to rescale for simplicity?
    fn set_mss(&mut self, mss: usize) {
        if self.mss != mss {
            let rescale = self.mss as f64 / mss as f64;
            self.cwnd *= rescale;
            self.ssthresh *= rescale;
            self.w_max *= rescale;
            self.w_max_last *= rescale;
            self.rwnd *= rescale;
            self.mss = mss;
        }
    }
}

// K is the number of seconds required to get back to w_max.
fn calc_k(w_max_in_mss_units: f64) -> f64 {
    const FACTOR: f64 = (1. - BETA_CUBIC) / C;
    (w_max_in_mss_units * FACTOR).cbrt()
}

fn w_cubic(t: Duration, k: f64, w_max_in_mss_units: f64) -> f64 {
    C * (t.as_secs_f64() - k).powf(3.) + w_max_in_mss_units
}

fn w_est(t: Duration, rtt: Duration, w_max_in_mss_units: f64) -> f64 {
    // [3*(1-beta_cubic)/(1+beta_cubic)]
    const FACTOR: f64 = 3. * (1. - BETA_CUBIC) / (1. + BETA_CUBIC); // 0.52
    w_max_in_mss_units * BETA_CUBIC + FACTOR * (t.as_secs_f64() / rtt.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use tracing::trace;

    use crate::{
        congestion::{
            CongestionController,
            cubic::{BETA_CUBIC, calc_k, w_cubic},
        },
        rtte::RttEstimator,
        test_util::setup_test_logging,
    };

    use super::Cubic;

    #[test]
    fn fast_start_recovers_small_windows_by_acked_bytes() {
        let now = Instant::now();
        let mut ctrl = Cubic::new(now, 1000, true);
        ctrl.set_remote_window(65536);
        ctrl.on_enter_recovery(now);
        assert_eq!(ctrl.window(), 7000);
        let mut rtt = RttEstimator::default();
        rtt.sample(Duration::from_millis(100));
        ctrl.increase(now, 0, &rtt);
        assert_eq!(ctrl.window(), 7000);
        ctrl.increase(now, 3500, &rtt);
        assert_eq!(ctrl.window(), 7500);
        let mut queued = ctrl;
        let mut delayed = rtt;
        delayed.sample(Duration::from_millis(400));
        queued.increase(now, 16000, &delayed);
        assert!((7500..8000).contains(&queued.window()));
        for expected in (8500..=14500).step_by(1000) {
            ctrl.increase(now, 16000, &rtt);
            assert_eq!(ctrl.window(), expected);
        }
        ctrl.on_enter_recovery(now);
        assert!(ctrl.startup_min_rtt.is_none());
        ctrl.set_remote_window(8000);
        ctrl.increase(now, 1000, &rtt);
        assert_eq!(ctrl.window(), 8000);
    }

    #[test]
    fn fast_start_respects_flow_control_and_slows_on_rtt_growth() {
        let now = Instant::now();
        let mut ctrl = Cubic::new(now, 528, true);
        assert_eq!(ctrl.window(), 0);
        ctrl.set_remote_window(2640);
        assert_eq!(ctrl.window(), 2640);
        ctrl.set_remote_window(65536);
        assert_eq!(ctrl.window(), 5280);
        let mut rtt = RttEstimator::default();
        rtt.sample(Duration::from_millis(60));
        ctrl.increase(now, 5280, &rtt);
        assert_eq!(ctrl.window(), 10560);
        rtt.sample(Duration::from_millis(260));
        ctrl.increase(now, 10560, &rtt);
        assert_eq!(ctrl.window(), 11088);
        ctrl.on_retransmission_timeout(now);
        assert_eq!(ctrl.window(), 1056);
        assert!(ctrl.startup_min_rtt.is_none());
    }

    #[test]
    fn test_w_cubic_zero() {
        for w_max_mss in 0usize..=1000 {
            let w_max_mss = w_max_mss as f64;
            let k = calc_k(w_max_mss);
            let actual = w_cubic(Duration::ZERO, k, w_max_mss);
            assert!((actual - w_max_mss * BETA_CUBIC).abs() <= 0.01);
        }
    }

    #[test]
    fn test_cubic_playground() {
        setup_test_logging();
        let mut now = Instant::now();
        let rtt = Duration::from_millis(50);
        let mut rtte = RttEstimator::default();
        let mut cubic = Cubic::new(now, 1500, false);
        cubic.set_remote_window(1024 * 1024);

        dbg!(&cubic);

        rtte.sample(rtt);

        for _ in 0..50 {
            now += rtt;
            cubic.increase(now, 1500, &rtte);
        }
        trace!(?cubic, "cubic after 50 MSS packets");

        now += rtt * 3;
        cubic.on_enter_recovery(now);
        trace!(?cubic, "cubic after triple duplicate acks");
        // Pretend there was a fast retransmit here.

        for _ in 0..500 {
            now += rtt;
            cubic.increase(now, 1500, &rtte);
        }

        trace!(?cubic, "cubic after 250 acked packets");

        now += Duration::from_secs(1);
        cubic.on_retransmission_timeout(now);

        trace!(?cubic, "cubic after RTO");

        for _ in 0..50 {
            now += rtt;
            cubic.increase(now, 1500, &rtte);
        }

        trace!(?cubic, "cubic after 50 acked packets");
    }
}
