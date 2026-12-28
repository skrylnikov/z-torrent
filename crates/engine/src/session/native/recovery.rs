use super::*;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::SystemTime;

// UDP connect selects a source address without sending a datagram.
fn source(bind: &str, target: &str) -> Option<IpAddr> {
    let socket = UdpSocket::bind(bind).ok()?;
    socket.connect(target).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

pub(super) fn default_ipv4() -> Option<Ipv4Addr> {
    match source("0.0.0.0:0", "192.0.2.1:9")? {
        IpAddr::V4(ip) => Some(ip),
        _ => None,
    }
}

type Routes = [Option<IpAddr>; 2];

fn routes() -> Routes {
    [
        default_ipv4().map(IpAddr::V4),
        source("[::]:0", "[2001:db8::1]:9"),
    ]
}

pub(super) struct Monitor {
    last: SystemTime,
    stable: Routes,
    previous: Routes,
}

impl Monitor {
    pub fn new() -> Self {
        let stable = routes();
        Self {
            last: SystemTime::now(),
            stable,
            previous: stable,
        }
    }

    pub fn poll(&mut self, session: &Native) {
        let now = SystemTime::now();
        // Monotonic time may stop during suspend.
        let wake = now.duration_since(self.last).unwrap_or_default() >= Duration::from_secs(15);
        self.last = now;
        if self.update(routes(), wake) {
            session.reconnect(wake);
        }
    }

    fn update(&mut self, current: Routes, wake: bool) -> bool {
        let confirmed = current == self.previous;
        self.previous = current;
        if !wake && (!confirmed || self.stable == current) {
            return false;
        }
        self.stable = current;
        wake || current != [None, None]
    }
}

impl Native {
    pub(super) fn reconnect(&self, wake: bool) {
        self.routes.lock().clear();
        self.public_incoming.store(0, Ordering::Relaxed);
        self.recovery
            .send_modify(|counts| counts[usize::from(!wake)] += 1);
    }
}

#[test]
fn debounce_routes_and_resume_on_same_address() {
    let online = [Some(Ipv4Addr::LOCALHOST.into()), None];
    let offline = [None, None];
    let mut m = Monitor {
        last: SystemTime::now(),
        stable: online,
        previous: online,
    };
    assert!(!m.update(offline, false));
    assert!(!m.update(online, false));
    assert!(!m.update(offline, false));
    assert!(!m.update(offline, false));
    assert!(!m.update(online, false));
    assert!(m.update(online, false));
    assert!(!m.update(online, false));
    assert!(m.update(online, true));
    assert!(!m.update(online, false));
}
