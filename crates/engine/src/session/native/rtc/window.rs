//! Count active senders to the same ICE destination across opted-in sessions.
//! The registry is touched only on activity transitions and at sample boundaries.
use parking_lot::Mutex;
use rtc_stack::{peer_connection::RTCPeerConnection, statistics::StatsSelector};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    sync::LazyLock,
    time::{Duration, Instant},
};

pub(super) const HIGH: usize = 512 * 1024;
const MIN: usize = 64 * 1024;
const SAMPLE: Duration = Duration::from_millis(50);
const IDLE: Duration = Duration::from_millis(250);
static SENDERS: LazyLock<Mutex<HashMap<Ipv4Addr, usize>>> = LazyLock::new(Default::default);

struct Sender(Ipv4Addr);

impl Sender {
    fn join(ip: Ipv4Addr) -> Self {
        *SENDERS.lock().entry(ip).or_default() += 1;
        Self(ip)
    }
    fn count(&self) -> usize {
        SENDERS.lock()[&self.0]
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let mut senders = SENDERS.lock();
        if let Some(n) = senders.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                senders.remove(&self.0);
            }
        }
    }
}

fn target(peers: usize, rate: f64, rtt: Option<f64>) -> usize {
    // Keep room for two round trips plus one frame. Do not cut a distant
    // path's queue until we have observed delivery on that path.
    let Some(seconds) = rtt else { return HIGH };
    if seconds >= 0.01 && rate == 0.0 {
        return HIGH;
    }
    // A single sender keeps the baseline. Only competing senders need
    // to divide the budget, even on a high-latency path.
    let floor = HIGH / peers;
    let flight = (rate * seconds * 2.0) as usize;
    floor.max(MIN.saturating_add(flight)).min(HIGH)
}

#[derive(Default, serde::Serialize)]
pub(super) struct Metrics {
    samples: u64,
    min_high_bytes: Option<usize>,
    peak_senders: usize,
    last_ice_rtt_ms: Option<f64>,
    peak_outstanding_bytes: usize,
}

#[derive(Default)]
pub(super) struct Window {
    sender: Option<Sender>,
    last_send: Option<Instant>,
    sample: Option<Instant>,
    next_stats: Option<Instant>,
    rtt: Option<f64>,
    uncounted: usize,
    peak: usize,
    rate: f64,
    high: usize,
}

impl Window {
    pub(super) fn sent(&mut self, now: Instant, n: usize) {
        self.uncounted += n;
        // Don't count idle peers sending keepalives and requests as seeders.
        if n >= 1024 || self.uncounted >= 4096 {
            self.last_send = Some(now);
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.last_send.map(|at| at + IDLE)
    }

    pub(super) fn update(
        &mut self,
        pc: &mut RTCPeerConnection,
        now: Instant,
        outstanding: usize,
        metrics: &Mutex<Metrics>,
    ) -> usize {
        let Some(deadline) = self.deadline() else {
            self.uncounted = outstanding;
            return HIGH;
        };
        if now >= deadline {
            *self = Self::default();
            self.uncounted = outstanding;
            return HIGH;
        }
        self.peak = self.peak.max(outstanding);
        let elapsed = self.sample.map(|at| now.duration_since(at));
        if elapsed.is_some_and(|dt| dt < SAMPLE) {
            return self.high;
        }
        if self.next_stats.is_none_or(|at| now >= at) {
            let pair = pc
                .sctp()
                .and_then(|s| s.transport().ice_transport().get_selected_candidate_pair());
            if let Some(ip) = pair.and_then(|p| p.remote().address.parse().ok())
                && self.sender.as_ref().is_none_or(|s| s.0 != ip)
            {
                self.sender = Some(Sender::join(ip));
            }
            self.rtt = pc
                .get_stats(now, StatsSelector::None)
                .candidate_pairs()
                .find(|pair| pair.nominated == Some(true))
                .and_then(|pair| pair.current_round_trip_time)
                .filter(|s| s.is_finite() && *s >= 0.0);
            self.next_stats = Some(now + Duration::from_secs(1));
        }
        if let Some(dt) = elapsed {
            let released = self.uncounted.saturating_sub(outstanding);
            let rate = released as f64 / dt.as_secs_f64();
            self.rate = if self.rate == 0.0 {
                rate
            } else {
                0.75 * self.rate + 0.25 * rate
            };
        }
        self.sample = Some(now);
        self.uncounted = outstanding;
        let peers = self.sender.as_ref().map_or(1, Sender::count);
        self.high = target(peers, self.rate, self.rtt);
        {
            let mut stats = metrics.lock();
            stats.samples += 1;
            stats.peak_outstanding_bytes = stats.peak_outstanding_bytes.max(self.peak);
            stats.min_high_bytes = Some(stats.min_high_bytes.unwrap_or(HIGH).min(self.high));
            stats.peak_senders = stats.peak_senders.max(peers);
            if let Some(seconds) = self.rtt {
                stats.last_ice_rtt_ms = Some(seconds * 1000.);
            }
        }
        tracing::trace!(peers, high=self.high, rtt=?self.rtt, rate=self.rate, "RTC send window");
        self.high
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_paths_share_the_budget_and_long_paths_keep_flight_capacity() {
        assert_eq!(target(8, 0., None), HIGH);
        assert_eq!(target(1, 0., Some(0.001)), HIGH);
        assert_eq!(target(4, 10_000_000., Some(0.001)), HIGH / 4);
        assert_eq!(target(64, 0., Some(0.001)), MIN);
        assert_eq!(target(1, 200_000., Some(0.1)), HIGH);
        assert_eq!(target(8, 0., Some(0.1)), HIGH);
        assert_eq!(target(8, 1_000_000., Some(0.1)), MIN + 200_000);
        assert_eq!(target(8, 10_000_000., Some(0.1)), HIGH);
    }

    #[test]
    fn idle_senders_release_their_share_and_restart_without_stale_rates() {
        let now = Instant::now();
        let mut pc = rtc_stack::peer_connection::RTCPeerConnectionBuilder::new()
            .build(now)
            .unwrap();
        let metrics = Mutex::default();
        let other = Sender::join(Ipv4Addr::new(192, 0, 2, 3));
        let mut w = Window::default();
        w.sent(now, 32);
        assert!(w.deadline().is_none());
        w.sender = Some(Sender::join(other.0));
        w.next_stats = Some(now + Duration::from_secs(1));
        w.rtt = Some(0.001);
        w.sent(now, MIN);
        assert_eq!(w.update(&mut pc, now, MIN, &metrics), HIGH / 2);
        w.update(&mut pc, now + SAMPLE, 0, &metrics);
        assert_eq!(w.rate, MIN as f64 / SAMPLE.as_secs_f64());
        assert_eq!(w.update(&mut pc, now + IDLE, 0, &metrics), HIGH);
        assert_eq!(other.count(), 1);
        assert_eq!(w.rate, 0.);
        assert!(w.deadline().is_none());
    }

    #[test]
    fn counts_are_per_destination_and_released_on_drop() {
        let a = Sender::join(Ipv4Addr::new(192, 0, 2, 1));
        let b = Sender::join(a.0);
        let c = Sender::join(Ipv4Addr::new(192, 0, 2, 2));
        assert_eq!(a.count(), 2);
        assert_eq!(c.count(), 1);
        drop(b);
        assert_eq!(a.count(), 1);
    }
}
