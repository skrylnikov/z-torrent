use std::time::{Duration, Instant};

use super::{Ack, Bbr, CongestionController, RttEstimator};
use crate::congestion::cubic::Cubic;

const STARTUP_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hybrid {
    cubic: Option<Cubic>,
    bbr: Bbr,
    delivered: usize,
    loss: bool,
    queued_since: Option<Instant>,
}

impl Hybrid {
    pub fn new(now: Instant, mss: usize, fast: bool) -> Self {
        Self {
            cubic: Some(Cubic::new(now, mss, fast)),
            bbr: Bbr::new(now, mss, fast),
            delivered: 0,
            loss: false,
            queued_since: None,
        }
    }
}

impl CongestionController for Hybrid {
    fn window(&self) -> usize {
        self.cubic
            .as_ref()
            .map_or_else(|| self.bbr.window(), Cubic::window)
    }

    fn sshthresh(&self) -> usize {
        self.cubic
            .as_ref()
            .map_or_else(|| self.bbr.sshthresh(), Cubic::sshthresh)
    }

    fn pacing_rate(&self, rtt: &RttEstimator) -> f64 {
        if self.cubic.is_some() {
            return 0.;
        }
        let rate = self.bbr.pacing_rate(rtt);
        if self.bbr.bandwidth == 0. {
            return rate;
        }
        let base = self.bbr.min_rtt;
        let budget = (base / 3).clamp(Duration::from_millis(20), Duration::from_millis(40));
        let queue = rtt.roundtrip_time().saturating_sub(base);
        // At the budget, match delivery. Limit backoff because RTT also includes reverse-path delay.
        let gain = (1.5 - 0.5 * queue.as_secs_f64() / budget.as_secs_f64()).max(0.9);
        rate.min((self.bbr.bandwidth * gain).max(self.bbr.mss as f64))
    }

    fn on_ack(&mut self, ack: Ack, rtt: &RttEstimator) {
        // Sample the same deliveries during startup so pacing has a measured rate at handoff.
        self.bbr.on_ack(ack, rtt);
        let Some(cubic) = &mut self.cubic else { return };
        cubic.on_ack(ack, rtt);
        if ack.delivered == 0 {
            return;
        }
        self.delivered = self.delivered.saturating_add(ack.delivered);
        let base = self.bbr.min_rtt;
        let queued =
            rtt.roundtrip_time().saturating_sub(base) > (base / 4).max(Duration::from_millis(20));
        let sustained = if queued {
            ack.now
                .duration_since(*self.queued_since.get_or_insert(ack.now))
                >= base
        } else {
            self.queued_since = None;
            false
        };
        if self.delivered >= STARTUP_BYTES && self.bbr.bandwidth > 0. && (self.loss || sustained) {
            // Do not release a larger shadow window in one burst.
            self.bbr.cwnd = self.bbr.cwnd.min(cubic.window().max(4 * self.bbr.mss));
            tracing::debug!(
                delivered = self.delivered,
                loss = self.loss,
                sustained,
                "switching from CUBIC to BBR"
            );
            self.cubic = None;
        }
    }

    fn smss(&self) -> usize {
        self.bbr.smss()
    }

    fn set_mss(&mut self, mss: usize) {
        if let Some(cubic) = &mut self.cubic {
            cubic.set_mss(mss);
        }
        self.bbr.set_mss(mss);
    }

    fn set_remote_window(&mut self, win: usize) {
        if let Some(cubic) = &mut self.cubic {
            cubic.set_remote_window(win);
        }
        self.bbr.set_remote_window(win);
    }

    fn on_enter_recovery(&mut self, now: Instant) {
        if let Some(cubic) = &mut self.cubic {
            self.loss = true;
            cubic.on_enter_recovery(now);
        }
        self.bbr.on_enter_recovery(now);
    }

    fn on_recovered(&mut self, cwnd: usize, threshold: usize) {
        if let Some(cubic) = &mut self.cubic {
            cubic.on_recovered(cwnd, threshold);
        }
        self.bbr.on_recovered(cwnd, threshold);
    }

    fn on_retransmission_timeout(&mut self, now: Instant) {
        if let Some(cubic) = &mut self.cubic {
            self.loss = true;
            self.queued_since = None;
            cubic.on_retransmission_timeout(now);
        }
        self.bbr.on_retransmission_timeout(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RTT: Duration = Duration::from_millis(60);

    fn ack(start: Instant, round: u32) -> Ack {
        Ack {
            now: start + RTT * round,
            cumulative: 8192,
            delivered: 8192,
            sample: Some(RTT),
            delay_us: 0,
            flight: 4096,
        }
    }

    fn estimator(sample: Duration) -> RttEstimator {
        let mut rtt = RttEstimator::default();
        rtt.sample(sample);
        rtt
    }

    #[test]
    fn pacing_tracks_queue_without_overriding_bbr_drain_or_timeout() {
        let now = Instant::now();
        let mut ctrl = Hybrid::new(now, 1024, true);
        ctrl.bbr.bandwidth = 1_000_000.;
        assert_eq!(ctrl.pacing_rate(&estimator(RTT)), 0.);
        ctrl.cubic = None;
        for (base, budget) in [(30, 20), (90, 30), (180, 40)] {
            ctrl.bbr.min_rtt = Duration::from_millis(base);
            let rate = |delay| ctrl.pacing_rate(&estimator(Duration::from_millis(base + delay)));
            assert_eq!(rate(0), 1_500_000.);
            assert_eq!(rate(budget), 1_000_000.);
            assert_eq!(rate(budget * 3), 900_000.);
            assert_eq!(rate(0), 1_500_000.);
        }
        let rtt = estimator(RTT);
        ctrl.on_enter_recovery(now);
        assert_eq!(ctrl.pacing_rate(&rtt), ctrl.bbr.pacing_rate(&rtt));
        ctrl.on_retransmission_timeout(now);
        assert_eq!(ctrl.pacing_rate(&rtt), ctrl.bbr.pacing_rate(&rtt));
    }

    #[test]
    fn stable_path_keeps_cubic_until_queue_persists_for_a_round() {
        let now = Instant::now();
        let mut ctrl = Hybrid::new(now, 1024, true);
        let mut cubic = Cubic::new(now, 1024, true);
        ctrl.set_remote_window(256 * 1024);
        cubic.set_remote_window(256 * 1024);
        for i in 0..12 {
            let rtt = estimator(if i == 8 || i == 11 { RTT * 2 } else { RTT });
            let packet = ack(now, i);
            ctrl.on_ack(packet, &rtt);
            cubic.on_ack(packet, &rtt);
            assert_eq!(ctrl.window(), cubic.window());
            assert_eq!(ctrl.pacing_rate(&rtt), 0.);
        }
        let queued = estimator(RTT * 2);
        ctrl.on_ack(ack(now, 12), &queued);
        assert!(ctrl.pacing_rate(&queued) > 0.);
        ctrl.on_retransmission_timeout(now + RTT * 13);
        assert!(ctrl.pacing_rate(&estimator(RTT)) > 0.);
    }

    #[test]
    fn early_recovery_waits_for_distinct_deliveries_and_a_rate_sample() {
        let now = Instant::now();
        let mut ctrl = Hybrid::new(now, 1024, false);
        ctrl.set_remote_window(128 * 1024);
        let rtt = estimator(RTT);
        ctrl.on_enter_recovery(now);
        ctrl.on_recovered(4096, 8192);
        for i in 0..7 {
            ctrl.on_ack(ack(now, i), &rtt);
        }
        ctrl.on_ack(
            Ack {
                delivered: 0,
                ..ack(now, 7)
            },
            &rtt,
        );
        assert_eq!(ctrl.pacing_rate(&rtt), 0.);
        let mut timeout = ctrl;
        ctrl.on_ack(ack(now, 8), &rtt);
        assert!(ctrl.pacing_rate(&rtt) > 0.);
        ctrl.set_mss(1200);
        ctrl.set_remote_window(500);
        assert_eq!((ctrl.smss(), ctrl.window()), (1200, 500));

        timeout.on_retransmission_timeout(now + RTT * 8);
        timeout.on_ack(ack(now, 9), &rtt);
        assert_eq!(timeout.pacing_rate(&rtt), 0.);
        timeout.on_ack(ack(now, 10), &rtt);
        assert!(timeout.pacing_rate(&rtt) > 0.);
    }
}
