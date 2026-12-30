// Experimental BBRv1 model. Estimate delivery over RTT-sized intervals instead
// of per-packet rate samples so compressed ACKs don't directly drive pacing.
pub mod hybrid;

use std::time::{Duration, Instant};

use super::{Ack, CongestionController};
use crate::rtte::RttEstimator;

const HIGH_GAIN: f64 = 2.885;
const CYCLE: [f64; 8] = [1.25, 0.75, 1., 1., 1., 1., 1., 1.];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Startup,
    Drain,
    ProbeBw(usize),
    ProbeRtt(Option<Instant>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bbr {
    mode: Mode,
    mss: usize,
    cwnd: usize,
    remote: usize,
    min_rtt: Duration,
    min_at: Instant,
    round_start: Option<Instant>,
    delivered: usize,
    rates: [f64; 10],
    index: usize,
    bandwidth: f64,
    full_bw: f64,
    plateau: u8,
}

impl Bbr {
    pub fn new(now: Instant, mss: usize, fast: bool) -> Self {
        Self {
            mode: Mode::Startup,
            mss,
            cwnd: mss * if fast { 10 } else { 4 },
            remote: 0,
            min_rtt: Duration::MAX,
            min_at: now,
            round_start: None,
            delivered: 0,
            rates: [0.; 10],
            index: 0,
            bandwidth: 0.,
            full_bw: 0.,
            plateau: 0,
        }
    }

    fn bdp(&self) -> usize {
        (self.bandwidth * self.min_rtt.as_secs_f64()) as usize
    }

    fn round(&mut self, now: Instant, elapsed: Duration) {
        self.rates[self.index] = self.delivered as f64 / elapsed.as_secs_f64();
        self.index = (self.index + 1) % self.rates.len();
        self.bandwidth = self.rates.iter().copied().fold(0., f64::max);
        self.round_start = Some(now);
        self.delivered = 0;
        match self.mode {
            Mode::Startup if self.bandwidth >= 1.25 * self.full_bw => {
                self.full_bw = self.bandwidth;
                self.plateau = 0;
            }
            Mode::Startup => {
                self.plateau += 1;
                if self.plateau >= 3 {
                    self.mode = Mode::Drain;
                }
            }
            Mode::ProbeBw(i) => self.mode = Mode::ProbeBw((i + 1) % CYCLE.len()),
            _ => {}
        }
    }
}

impl CongestionController for Bbr {
    fn window(&self) -> usize {
        let cwnd = if matches!(self.mode, Mode::ProbeRtt(_)) {
            4 * self.mss
        } else {
            self.cwnd
        };
        cwnd.min(self.remote)
    }

    fn pacing_rate(&self, rtt: &RttEstimator) -> f64 {
        let gain = match self.mode {
            Mode::Startup => HIGH_GAIN,
            Mode::Drain => 1. / HIGH_GAIN,
            Mode::ProbeBw(i) => CYCLE[i],
            Mode::ProbeRtt(_) => 1.,
        };
        let startup = self.cwnd as f64 / rtt.roundtrip_time().as_secs_f64().max(0.001);
        let rate = if self.bandwidth == 0. {
            startup
        } else {
            self.bandwidth
        };
        (gain * rate).max(self.mss as f64)
    }

    fn on_ack(&mut self, ack: Ack, _: &RttEstimator) {
        if ack.delivered == 0 {
            return;
        }
        let now = ack.now;
        let expired = now.duration_since(self.min_at) >= Duration::from_secs(10);
        if let Some(sample) = ack.sample {
            let rtt = sample.max(Duration::from_millis(1));
            if rtt < self.min_rtt || expired {
                self.min_rtt = rtt;
                self.min_at = now;
            }
        }
        if self.min_rtt == Duration::MAX {
            return;
        }

        let start = *self.round_start.get_or_insert(now);
        self.delivered += ack.delivered;
        if now.duration_since(start) >= self.min_rtt {
            self.round(now, now.duration_since(start));
        }
        if expired && matches!(self.mode, Mode::ProbeBw(_)) {
            self.mode = Mode::ProbeRtt(None);
        }
        match self.mode {
            Mode::Drain if ack.flight <= self.bdp() => self.mode = Mode::ProbeBw(0),
            Mode::ProbeRtt(None) if ack.flight <= 4 * self.mss => {
                self.mode =
                    Mode::ProbeRtt(Some(now + Duration::from_millis(200).max(self.min_rtt)));
            }
            Mode::ProbeRtt(Some(end)) if now >= end => {
                self.min_at = now;
                self.mode = Mode::ProbeBw(0);
            }
            _ => {}
        }
        let target = if self.bandwidth == 0. {
            usize::MAX
        } else if self.mode == Mode::Startup {
            self.cwnd.max((HIGH_GAIN * self.bdp() as f64) as usize)
        } else {
            self.bdp().saturating_mul(2).max(4 * self.mss)
        };
        self.cwnd = self
            .cwnd
            .saturating_add(ack.delivered)
            .min(target)
            .min(self.remote.max(4 * self.mss));
    }

    fn sshthresh(&self) -> usize {
        self.cwnd
    }
    fn smss(&self) -> usize {
        self.mss
    }
    fn set_mss(&mut self, mss: usize) {
        self.mss = mss;
        self.cwnd = self.cwnd.max(4 * mss);
    }
    fn set_remote_window(&mut self, win: usize) {
        self.remote = win;
    }
    fn on_enter_recovery(&mut self, _: Instant) {
        self.cwnd = (self.cwnd.saturating_mul(7) / 10).max(4 * self.mss);
        if self.mode == Mode::Startup && self.bandwidth > 0. {
            self.mode = Mode::Drain;
        }
    }
    fn on_recovered(&mut self, cwnd: usize, _: usize) {
        self.cwnd = cwnd.max(4 * self.mss);
    }
    fn on_retransmission_timeout(&mut self, now: Instant) {
        let remote = self.remote;
        *self = Self::new(now, self.mss, false);
        self.remote = remote;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plateau_drain_probe_and_timeout() {
        let start = Instant::now();
        let rtt = Duration::from_millis(50);
        let mut bbr = Bbr::new(start, 1000, true);
        let mut estimator = RttEstimator::default();
        estimator.sample(rtt);
        bbr.set_remote_window(100_000);
        let mut ack = Ack {
            now: start,
            delivered: 5000,
            cumulative: 5000,
            sample: Some(rtt),
            flight: 20_000,
            delay_us: 0,
        };
        for i in 0..=4 {
            ack.now = start + i * rtt;
            bbr.on_ack(ack, &estimator);
        }
        assert_eq!(bbr.mode, Mode::Drain);
        let drain_rate = bbr.pacing_rate(&estimator);
        ack.flight = 2000;
        bbr.on_ack(ack, &estimator);
        assert_eq!(bbr.mode, Mode::ProbeBw(0));
        assert!(bbr.pacing_rate(&estimator) > drain_rate);
        ack.now = start + Duration::from_secs(11);
        bbr.on_ack(ack, &estimator);
        assert!(matches!(bbr.mode, Mode::ProbeRtt(Some(_))));
        assert_eq!(bbr.window(), 4000);
        ack.now += Duration::from_millis(200);
        bbr.on_ack(ack, &estimator);
        assert_eq!(bbr.mode, Mode::ProbeBw(0));
        bbr.set_remote_window(500);
        bbr.on_retransmission_timeout(ack.now);
        assert_eq!(bbr.mode, Mode::Startup);
        assert_eq!(bbr.window(), 500);
        assert_eq!(bbr.bandwidth, 0.);
    }
}
