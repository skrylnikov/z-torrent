// Modified by Z-Torrent from librqbit-utp 0.7.0.
// Calculations for payload sizes that we should be sending, based on MTU and successfully
// delivered payloads so far. Binary searches (probes) the payload size until convergence.
use crate::constants::{IPV4_HEADER, IPV6_HEADER, UDP_HEADER, UTP_HEADER};

pub(crate) const MAX_PADDING: usize = 2 + u8::MAX as usize;

#[derive(Clone, Copy, Debug)]
pub struct SegmentSizes {
    // The minimum uTP payload size that we know can go through the link.
    min_ss: u16,
    // The maximum uTP payload size to probe for. Calculated from link MTU
    // (default 1500, ethernet)
    max_ss: u16,

    cooldown_remaining_packets: u16,
    cooldown_max_packets: u16,
    fast_start: bool,
}

pub struct SegmentSizesConfig {
    pub fast_start: bool,
    pub is_ipv4: bool,
    pub link_mtu: u16,
    pub probe_expiry_cooldown_packets: u16,
}

impl Default for SegmentSizesConfig {
    fn default() -> Self {
        Self {
            fast_start: false,
            is_ipv4: true,
            link_mtu: 1500,
            probe_expiry_cooldown_packets: 3,
        }
    }
}

impl SegmentSizes {
    pub fn new(config: SegmentSizesConfig) -> Self {
        let ip_header_size = if config.is_ipv4 {
            IPV4_HEADER
        } else {
            IPV6_HEADER
        };
        let default_min_mtu = if config.is_ipv4 { 576 } else { 1280 };

        let calc = |mtu: u16| mtu - ip_header_size - UTP_HEADER - UDP_HEADER;

        // If the user provided too small MTU, clamp it up to 1 byte.
        let link_mtu = config
            .link_mtu
            .max(ip_header_size + UDP_HEADER + UTP_HEADER + 1);
        let min_mtu = default_min_mtu.min(link_mtu);
        let max_mtu = link_mtu;

        let min_ss = calc(min_mtu);
        let max_ss = calc(max_mtu);
        Self {
            min_ss,
            max_ss,
            cooldown_remaining_packets: 1,
            cooldown_max_packets: config.probe_expiry_cooldown_packets,
            fast_start: config.fast_start,
        }
    }

    pub fn on_payload_delivered(&mut self, payload_size: usize) {
        let payload_size = payload_size.min(u16::MAX as usize) as u16;
        self.min_ss = self.min_ss.max(payload_size);
        self.max_ss = self.max_ss.max(self.min_ss);
    }

    pub fn mss(&self) -> u16 {
        self.min_ss
    }

    pub fn max_ss(&self) -> u16 {
        self.max_ss
    }

    pub(crate) fn next_segment_size(&mut self, probe_window: usize) -> u16 {
        if self.cooldown_remaining_packets == 0 {
            // Keep a single probe at the end of the flight.
            let probe = self.next_probe();
            if probe_window >= self.min_ss as usize + probe as usize {
                return self.min_ss;
            }
            self.cooldown_remaining_packets = self.cooldown_max_packets;
            return probe;
        }
        self.cooldown_remaining_packets = self.cooldown_remaining_packets.saturating_sub(1);
        self.min_ss
    }

    // A probe adds a skippable extension. Even a one-byte MTU increase needs two header bytes.
    pub(crate) fn split_probe(&self, size: usize) -> (usize, usize) {
        let mss = usize::from(self.min_ss);
        if size <= mss {
            return (size, 0);
        }
        let padding = (size - mss).max(2);
        (size - padding, padding)
    }

    fn next_probe(&self) -> u16 {
        // Once a 1200-byte payload works, spend at most one more RTT on a standard link.
        if self.fast_start && self.min_ss >= 1200 && self.max_ss - self.min_ss <= 256 {
            return self.max_ss;
        }
        let step = ((self.max_ss - self.min_ss) / 2 + 1).min(MAX_PADDING as u16);
        self.min_ss.saturating_add(step).min(self.max_ss)
    }

    pub fn is_probing(&self) -> bool {
        self.next_probe() > self.min_ss
    }

    pub fn on_probe_failed(&mut self, size: usize) {
        if self.fast_start && self.min_ss >= 1200 {
            self.max_ss = self.min_ss;
            return;
        }
        self.max_ss = self
            .max_ss
            .min((size as u16).saturating_sub(1))
            .max(self.min_ss);
    }

    pub fn disarm_cooldown(&mut self) {
        self.cooldown_remaining_packets = 0;
    }

    pub fn log_debug(&self) -> impl std::fmt::Debug + '_ {
        struct D<'a>(&'a SegmentSizes);
        impl std::fmt::Debug for D<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "min_ss={}:max_ss={}", self.0.min_ss, self.0.max_ss)
            }
        }
        D(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_start_stops_after_a_failed_ceiling_probe() {
        let mut sizes = SegmentSizes::new(SegmentSizesConfig {
            fast_start: true,
            ..Default::default()
        });
        sizes.on_payload_delivered(1222);
        assert_eq!(sizes.next_probe(), 1452);
        sizes.on_probe_failed(1452);
        assert_eq!(sizes.mss(), 1222);
        assert!(!sizes.is_probing());
    }
}
