// Experimental LEDBAT (RFC 6817). Subtract offsets modulo 2^32, since
// the two socket clocks do not have a common origin.
use std::time::Instant;

use super::{Ack, CongestionController};
use crate::rtte::RttEstimator;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ledbat {
    remote: usize,
    mss: usize,
    cwnd: f64,
    origin: Option<u32>,
    started: Instant,
    minute: u64,
    baseline: [i32; 10],
    recent: [i32; 3],
    index: usize,
}

impl Ledbat {
    pub fn new(now: Instant, mss: usize, fast: bool) -> Self {
        Self {
            remote: 0,
            mss,
            cwnd: (mss * if fast { 10 } else { 2 }) as f64,
            origin: None,
            started: now,
            minute: 0,
            baseline: [i32::MAX; 10],
            recent: [i32::MAX; 3],
            index: 0,
        }
    }

    fn queue_us(&mut self, now: Instant, delay: u32) -> f64 {
        let minute = now.duration_since(self.started).as_secs() / 60;
        if minute != self.minute {
            let count = (minute - self.minute).min(10) as usize;
            self.baseline.rotate_right(count);
            self.baseline[..count].fill(i32::MAX);
            self.minute = minute;
            self.recent.fill(i32::MAX);
        }
        let sample = delay.wrapping_sub(*self.origin.get_or_insert(delay)) as i32;
        self.baseline[0] = self.baseline[0].min(sample);
        self.recent[self.index] = sample;
        self.index = (self.index + 1) % self.recent.len();
        let base = *self.baseline.iter().min().unwrap();
        let current = *self.recent.iter().min().unwrap();
        f64::from(current.saturating_sub(base))
    }
}

impl CongestionController for Ledbat {
    fn window(&self) -> usize {
        (self.cwnd as usize).min(self.remote)
    }
    fn sshthresh(&self) -> usize {
        self.cwnd as usize
    }
    fn smss(&self) -> usize {
        self.mss
    }
    fn set_mss(&mut self, mss: usize) {
        self.mss = mss;
        self.cwnd = self.cwnd.max((2 * mss) as f64);
    }
    fn set_remote_window(&mut self, win: usize) {
        self.remote = win;
    }
    fn on_ack(&mut self, ack: Ack, _: &RttEstimator) {
        if ack.delivered == 0 {
            return;
        }
        let queue = self.queue_us(ack.now, ack.delay_us);
        let off_target = (1. - queue / 100_000.).max(-1.);
        let change = off_target * self.mss as f64 * (ack.delivered as f64 / self.cwnd).min(1.);
        self.cwnd = (self.cwnd + change)
            .min(self.remote as f64)
            .max((2 * self.mss) as f64);
    }
    fn on_enter_recovery(&mut self, _: Instant) {
        self.cwnd = (self.cwnd / 2.).max((2 * self.mss) as f64);
    }
    fn on_recovered(&mut self, cwnd: usize, _: usize) {
        self.cwnd = cwnd.max(2 * self.mss) as f64;
    }
    fn on_retransmission_timeout(&mut self, _: Instant) {
        self.cwnd = (2 * self.mss) as f64;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn delay_wrap_queue_and_base_expiry() {
        let now = Instant::now();
        let mut ctrl = Ledbat::new(now, 1000, true);
        ctrl.set_remote_window(65536);
        let mut ack = Ack {
            now,
            cumulative: 1000,
            delivered: 1000,
            delay_us: u32::MAX - 500,
            sample: None,
            flight: 0,
        };
        let rtt = RttEstimator::default();
        ctrl.on_ack(ack, &rtt);
        assert!(ctrl.window() > 10_000);
        ack.delay_us = ack.delay_us.wrapping_add(180_000);
        for _ in 0..2 {
            ctrl.on_ack(ack, &rtt);
        }
        let high = ctrl.window();
        ctrl.on_ack(ack, &rtt);
        assert!(ctrl.window() < high);
        assert_eq!(
            ctrl.queue_us(now + Duration::from_secs(600), ack.delay_us),
            0.
        );
        ctrl.set_remote_window(0);
        assert_eq!(ctrl.window(), 0);
    }
}
