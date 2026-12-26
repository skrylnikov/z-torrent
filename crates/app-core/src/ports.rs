use std::{net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinSet};
use ztorrent_rust::{Client, PortMapping};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    #[default]
    Idle,
    #[allow(dead_code)] // Only the desktop displays an in-flight probe.
    Checking,
    Open,
    NotConfirmed,
    TunnelNotConfirmed,
    Unavailable,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Check {
    pub probe: Probe,
    pub ip: Option<Ipv4Addr>,
    pub different_routes: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    pub mapping: [PortMapping; 2],
    pub incoming: [bool; 2],
    pub live: [usize; 2],
    pub check: Check,
}

impl Network {
    pub fn status(self, index: usize, ru: bool) -> String {
        let mode = match self.mapping[index] {
            PortMapping::Off => tr!(ru, "Автопроброс выключен", "Automatic forwarding off"),
            PortMapping::Searching => tr!(ru, "Поиск роутера…", "Finding router…"),
            PortMapping::NatPmp => tr!(ru, "Проброшен через NAT-PMP", "Forwarded via NAT-PMP"),
            PortMapping::Upnp => tr!(ru, "Проброшен через UPnP", "Forwarded via UPnP"),
            PortMapping::NoRouter => {
                tr!(
                    ru,
                    "Нет ответа NAT-PMP и UPnP",
                    "No NAT-PMP or UPnP response"
                )
            }
            PortMapping::Refused => tr!(
                ru,
                "Не удалось создать правило UPnP",
                "Could not create UPnP rule"
            ),
        };
        format!("{mode}  ·  {}", self.evidence(index, ru))
    }

    pub fn evidence(self, index: usize, ru: bool) -> String {
        if self.live[index] > 0 {
            tf!(
                ru,
                "Входящих извне сейчас — {}",
                "Active inbound connections — {}",
                self.live[index]
            )
        } else if self.incoming[index] {
            tr!(
                ru,
                "Были входящие за сеанс",
                "Inbound connections this session"
            )
            .into()
        } else if index == 0 && self.check.probe == Probe::Open {
            tr!(ru, "Проверка IPv4 успешна", "IPv4 check passed").into()
        } else {
            tr!(ru, "Входящих извне пока нет", "No inbound connections yet").into()
        }
    }

    pub fn result(self, ru: bool) -> Option<&'static str> {
        Some(match self.check.probe {
            Probe::Idle | Probe::Checking => return None,
            Probe::Open => tr!(
                ru,
                "Transmission подтвердил доступ по TCP через IPv4.",
                "Transmission confirmed TCP access over IPv4."
            ),
            Probe::TunnelNotConfirmed => {
                tr!(
                    ru,
                    "Проверка через туннель не удалась. Доступ через роутер не проверен.",
                    "Tunnel check failed. Router access was not tested."
                )
            }
            Probe::NotConfirmed if self.live[0] > 0 => {
                tr!(
                    ru,
                    "Transmission не смог подключиться по IPv4. Входящие TCP-соединения с пирами активны.",
                    "Transmission could not connect over IPv4. Inbound TCP peer connections are active."
                )
            }
            Probe::NotConfirmed => {
                tr!(
                    ru,
                    "Transmission не смог подключиться по IPv4. Проверьте маршрут и проброс TCP.",
                    "Transmission could not connect over IPv4. Check routing and TCP forwarding."
                )
            }
            Probe::Unavailable => tr!(
                ru,
                "Не удалось получить результат от Transmission.",
                "No result from Transmission."
            ),
        })
    }
}

pub struct Forwarding {
    tasks: JoinSet<()>,
    states: Vec<watch::Receiver<PortMapping>>,
}
impl Forwarding {
    pub fn start(client: &Arc<Client>, enabled: bool, utp: bool) -> Self {
        let mut tasks = JoinSet::new();
        let mut states = Vec::new();
        if enabled {
            for udp in [false, true] {
                if udp && !utp {
                    continue;
                }
                let (tx, rx) = watch::channel(PortMapping::Searching);
                states.push(rx);
                let client = client.clone();
                tasks.spawn(async move {
                    client.forward_port(udp, tx).await;
                });
            }
        }
        Self { tasks, states }
    }
    pub fn snapshot(&self, client: &Client, check: Check) -> Network {
        Network {
            mapping: std::array::from_fn(|i| {
                self.states.get(i).map(|s| *s.borrow()).unwrap_or_default()
            }),
            incoming: client.public_incoming(),
            live: client.live_incoming(),
            check,
        }
    }
    pub async fn shutdown(mut self) {
        self.states.clear();
        let _ = tokio::time::timeout(Duration::from_secs(4), async {
            while self.tasks.join_next().await.is_some() {}
        })
        .await;
    }
}

fn parse_response(value: &str) -> Probe {
    match value.trim() {
        "1" => Probe::Open,
        "0" => Probe::NotConfirmed,
        _ => Probe::Unavailable,
    }
}

// Query the route to this particular server, since split tunnels can override the default route.
#[cfg(windows)]
async fn route(ip: std::net::IpAddr) -> Option<String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::GetBestInterface;
    let std::net::IpAddr::V4(ip) = ip else {
        return None;
    };
    let mut index = 0;
    // GetBestInterface accepts an IPv4 address in network byte order.
    let result = unsafe { GetBestInterface(u32::from_ne_bytes(ip.octets()), &mut index) };
    (result == 0).then(|| index.to_string())
}

#[cfg(not(windows))]
async fn route(ip: std::net::IpAddr) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        #[cfg(target_os = "macos")]
        let output = std::process::Command::new("/sbin/route")
            .args(["-n", "get", &ip.to_string()])
            .output();
        #[cfg(target_os = "linux")]
        let output = std::process::Command::new("ip")
            .args(["route", "get", &ip.to_string()])
            .output();
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let output: std::io::Result<std::process::Output> =
            Err(std::io::ErrorKind::Unsupported.into());
        let out = output.ok()?;
        if !out.status.success() {
            return None;
        }
        interface(&String::from_utf8_lossy(&out.stdout)).map(str::to_owned)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(any(not(windows), test))]
fn interface(route: &str) -> Option<&str> {
    let mut fields = route.split_whitespace();
    while let Some(field) = fields.next() {
        if matches!(field, "interface:" | "dev") {
            return fields.next();
        }
    }
    None
}

fn is_tunnel(name: &str) -> bool {
    ["utun", "tun", "wg", "ppp"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

impl Check {
    pub fn target(self, port: u16, ru: bool) -> Option<String> {
        match self.probe {
            Probe::Idle | Probe::Checking => None,
            _ => Some(match self.ip {
                Some(ip) => format!("{ip}:{port}"),
                None => tr!(ru, "Адрес не определён", "Unknown address").into(),
            }),
        }
    }
}

async fn fetch(
    client: &reqwest::Client,
    url: &str,
    seconds: u64,
) -> Option<(String, Option<String>)> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(seconds))
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let remote = response.remote_addr();
    let body = response.text().await.ok()?;
    let via = match remote {
        Some(addr) => route(addr.ip()).await,
        None => None,
    };
    Some((body, via))
}

/// Only on explicit request. Neither service receives torrent metadata.
pub async fn check_tcp(port: u16) -> Check {
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .local_address(std::net::IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return Check {
            probe: Probe::Unavailable,
            ..Default::default()
        };
    };
    let url = format!("https://portcheck.transmissionbt.com/{port}");
    let (tcp, address) = tokio::join!(
        fetch(&client, &url, 20),
        fetch(&client, "https://api.ipify.org", 5)
    );
    combine(tcp, address)
}

fn combine(
    tcp: Option<(String, Option<String>)>,
    address: Option<(String, Option<String>)>,
) -> Check {
    let (response, via) = tcp.unwrap_or_default();
    let (raw, ip_via) = address.unwrap_or_default();
    let mut probe = parse_response(&response);
    if probe == Probe::NotConfirmed && via.as_deref().is_some_and(is_tunnel) {
        probe = Probe::TunnelNotConfirmed;
    }
    Check {
        probe,
        ip: raw.trim().parse().ok(),
        different_routes: matches!((via,ip_via),(Some(a),Some(b)) if a!=b),
    }
}

#[test]
fn separate_ip_and_probe_results() {
    let tcp = Some(("1".into(), Some("utun15".into())));
    let check = combine(
        tcp.clone(),
        Some(("192.0.2.1\n".into(), Some("en0".into()))),
    );
    assert!(check.different_routes);
    assert_eq!(
        check.target(63179, false).as_deref(),
        Some("192.0.2.1:63179")
    );
    let missing = combine(tcp, None);
    assert!(missing.probe == Probe::Open && missing.ip.is_none());
    assert!(combine(None, Some(("invalid".into(), None))).ip.is_none());
    assert!(
        Check {
            probe: Probe::Checking,
            ..Default::default()
        }
        .target(63179, false)
        .is_none()
    );
}

#[test]
fn check_distinguishes_service_failure() {
    assert!(parse_response("1\n") == Probe::Open);
    assert!(parse_response("0") == Probe::NotConfirmed);
    assert!(parse_response("<html>") == Probe::Unavailable);
}

#[test]
fn negative_probe_preserves_incoming_evidence() {
    let ru = false;
    let mut net = Network {
        check: Check {
            probe: Probe::NotConfirmed,
            ..Default::default()
        },
        incoming: [true, true],
        live: [2, 1],
        ..Default::default()
    };
    assert!(
        net.result(false)
            .unwrap()
            .contains(tr!(ru, "активны", "active"))
    );
    assert!(
        net.status(0, false)
            .contains(tr!(ru, "сейчас — 2", "connections — 2"))
    );
    net.live[0] = 0;
    assert!(
        !net.result(false)
            .unwrap()
            .contains(tr!(ru, "активны", "active"))
    );
    assert!(
        net.status(0, false)
            .contains(tr!(ru, "за сеанс", "this session"))
    );
    assert!(interface("interface: utun15").is_some_and(is_tunnel));
    assert!(interface("via 10.1.1.1 dev wg0").is_some_and(is_tunnel));
    assert!(!interface("interface: en0").is_some_and(is_tunnel));
}

#[tokio::test]
#[ignore = "manual external IPv4 check for the running client"]
async fn live_probe() {
    let port = std::env::var("ZT_TEST_PORT").unwrap().parse().unwrap();
    let result = check_tcp(port).await;
    println!(
        "{}",
        Network {
            check: result,
            ..Default::default()
        }
        .result(false)
        .unwrap()
    );
    assert!(result.probe != Probe::Unavailable);
    assert!(result.ip.is_some());
}
