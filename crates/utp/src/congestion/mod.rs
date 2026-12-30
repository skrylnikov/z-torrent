// Modified by Z-Torrent from librqbit-utp 0.7.0.
pub mod bbr;
pub mod cubic;
pub mod ledbat;
pub mod tracing;

use std::time::Instant;

use crate::rtte::RttEstimator;

#[derive(Clone, Copy, Debug)]
pub struct Ack {
    pub now: Instant,
    pub cumulative: usize,
    pub delivered: usize,
    pub sample: Option<std::time::Duration>,
    pub delay_us: u32,
    pub flight: usize,
}

#[allow(unused_variables)]
pub trait CongestionController: Send + Sync + core::fmt::Debug {
    /// Returns the number of bytes that can be sent.
    fn window(&self) -> usize;

    fn sshthresh(&self) -> usize;

    fn set_mss(&mut self, mss: usize);

    fn smss(&self) -> usize;

    fn on_recovered(&mut self, new_cwnd_bytes: usize, new_sshthresh: usize);

    /// Increase the window on ACK
    fn on_ack(&mut self, ack: Ack, rtt: &RttEstimator);

    /// Payload bytes per second. Zero disables pacing.
    fn pacing_rate(&self, rtt: &RttEstimator) -> f64 {
        0.
    }

    // NOT fast retransmit
    // flight_size per rfc5681
    fn on_retransmission_timeout(&mut self, now: Instant);

    fn on_enter_recovery(&mut self, now: Instant);

    fn set_remote_window(&mut self, win: usize);
}
