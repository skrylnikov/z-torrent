//! RFC 6886. The session advertises one port, shared by TCP and uTP.
use super::*;
use std::net::{IpAddr, Ipv4Addr, SocketAddrV4};
use std::sync::atomic::AtomicBool;
use tokio::net::UdpSocket;

const LEASE: u32 = 3600;

#[cfg(target_os = "macos")]
fn gateway() -> Result<Ipv4Addr> {
    let output = std::process::Command::new("/sbin/route")
        .args(["-n", "get", "default"])
        .output()?;
    let text = std::str::from_utf8(&output.stdout)?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("gateway:")?.trim().parse().ok())
        .context("no default IPv4 gateway")
}

#[cfg(target_os = "linux")]
fn gateway() -> Result<Ipv4Addr> {
    fs::read_to_string("/proc/net/route")?
        .lines()
        .filter_map(|line| {
            let cols: Vec<_> = line.split_whitespace().collect();
            if cols.get(1)? != &"00000000" || u32::from_str_radix(cols.get(3)?, 16).ok()? & 3 != 3 {
                return None;
            }
            Some((
                cols.get(6)?.parse::<u32>().ok()?,
                Ipv4Addr::from(u32::from_str_radix(cols.get(2)?, 16).ok()?.to_le_bytes()),
            ))
        })
        .min_by_key(|r| r.0)
        .map(|r| r.1)
        .context("no default IPv4 gateway")
}

fn request(op: u8, internal: u16, external: u16, lifetime: u32) -> [u8; 12] {
    let mut msg = [0; 12];
    msg[1] = op;
    msg[4..6].copy_from_slice(&internal.to_be_bytes());
    msg[6..8].copy_from_slice(&external.to_be_bytes());
    msg[8..].copy_from_slice(&lifetime.to_be_bytes());
    msg
}

struct Leases {
    socket: UdpSocket,
    internal: u16,
    protocols: Vec<u8>,
}

impl Leases {
    async fn map(&self, op: u8, preferred: u16) -> Result<(u16, u32)> {
        let msg = request(op, self.internal, preferred, LEASE);
        let mut buf = [0; 17];
        for delay in [250, 500, 1000] {
            self.socket.send(&msg).await?;
            let reply = async {
                loop {
                    let len = self.socket.recv(&mut buf).await?;
                    if len < 8 || buf[..2] != [0, 128 + op] {
                        continue;
                    }
                    let code = u16::from_be_bytes([buf[2], buf[3]]);
                    ensure!(code == 0, "NAT-PMP error {code}");
                    if len != 16 || buf[8..10] != msg[4..6] {
                        continue;
                    }
                    let port = u16::from_be_bytes([buf[10], buf[11]]);
                    let lifetime = u32::from_be_bytes(buf[12..16].try_into().unwrap());
                    ensure!(port != 0 && lifetime > 0, "invalid NAT-PMP lease");
                    return Ok((port, lifetime));
                }
            };
            if let Ok(result) = timeout(Duration::from_millis(delay), reply).await {
                return result;
            }
        }
        bail!("NAT-PMP gateway timed out")
    }
}

impl Drop for Leases {
    fn drop(&mut self) {
        for &op in &self.protocols {
            let _ = self.socket.try_send(&request(op, self.internal, 0, 0));
        }
    }
}

pub(super) struct Mapping {
    pub port: u16,
    gateway: SocketAddrV4,
    active: Arc<AtomicBool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Mapping {
    pub async fn start(
        cfg: &Config,
        listen: SocketAddr,
        cancel: CancellationToken,
    ) -> Result<Option<Self>> {
        if !cfg.nat_pmp.unwrap_or(false) {
            ensure!(
                cfg.nat_pmp_gateway.is_none(),
                "nat_pmp_gateway requires nat_pmp"
            );
            return Ok(None);
        }
        ensure!(!cfg.upnp.unwrap_or(false), "choose NAT-PMP or UPnP");
        ensure!(
            cfg.tcp.unwrap_or(true) || cfg.utp.unwrap_or(false),
            "NAT-PMP needs TCP or uTP"
        );
        let gateway = match cfg.nat_pmp_gateway {
            Some(addr) => addr,
            None => SocketAddrV4::new(gateway()?, 5351),
        };
        ensure!(
            gateway.port() != 0
                && !gateway.ip().is_unspecified()
                && !gateway.ip().is_multicast()
                && !gateway.ip().is_broadcast(),
            "invalid NAT-PMP gateway"
        );
        let ip = match listen.ip() {
            IpAddr::V4(a) => a,
            IpAddr::V6(a) if a.is_unspecified() => Ipv4Addr::UNSPECIFIED,
            _ => bail!("NAT-PMP requires an IPv4 listener"),
        };
        let socket = UdpSocket::bind((ip, 0)).await?;
        socket.connect(gateway).await?;
        let mut leases = Leases {
            socket,
            internal: listen.port(),
            protocols: Vec::new(),
        };
        let mut port = cfg.announce_port.unwrap_or(listen.port());
        let mut lifetime = LEASE;
        for (op, enabled) in [(2, cfg.tcp.unwrap_or(true)), (1, cfg.utp.unwrap_or(false))] {
            if !enabled {
                continue;
            }
            let (assigned, seconds) = leases.map(op, port).await?;
            leases.protocols.push(op);
            ensure!(
                assigned == port || (leases.protocols.len() == 1 && cfg.announce_port.is_none()),
                "NAT-PMP did not grant a common advertised port"
            );
            port = assigned;
            lifetime = lifetime.min(seconds);
        }
        let active = Arc::new(AtomicBool::new(true));
        let status = active.clone();
        let task = tokio::spawn(async move {
            let renew = async {
                loop {
                    tokio::time::sleep(Duration::from_millis(u64::from(lifetime) * 500)).await;
                    lifetime = LEASE;
                    let mut healthy = true;
                    for &op in &leases.protocols {
                        match leases.map(op, port).await {
                            Ok((p, seconds)) if p == port => lifetime = lifetime.min(seconds),
                            _ => {
                                healthy = false;
                                lifetime = lifetime.min(10);
                            }
                        }
                    }
                    status.store(healthy, Ordering::Relaxed);
                }
            };
            tokio::select! { _=cancel.cancelled()=>(), _=renew=>() }
            drop(leases);
        });
        Ok(Some(Self {
            port,
            gateway,
            active,
            task: Mutex::new(Some(task)),
        }))
    }

    pub fn status(&self) -> Value {
        json!({"active":self.active.load(Ordering::Relaxed),"gateway":self.gateway,"port":self.port})
    }
    pub async fn stopped(&self) {
        let task = self.task.lock().take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}
