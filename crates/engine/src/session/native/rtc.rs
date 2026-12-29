mod ice;
mod rust;
mod window;
use super::*;
pub(super) use rust::{Channel as Peer, Signals};

#[derive(Clone)]
pub(super) struct Settings {
    pub low_latency: bool,
    pub public_trackers_only: bool,
    ports: Option<[u16; 2]>,
    relay_only: bool,
    servers: Arc<Vec<url::Url>>,
    pub host: Option<std::net::Ipv4Addr>,
    adaptive: Option<Arc<parking_lot::Mutex<window::Metrics>>>,
    slots: Arc<Semaphore>,
}

fn ice_url(server: &str) -> Option<url::Url> {
    if server.len() > 2048 || server.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, address) = server.split_once(':')?;
    if !matches!(scheme, "stun" | "turn") {
        return None;
    }
    let host = address.strip_prefix("//").unwrap_or(address);
    let host = host.strip_suffix("?transport=udp").unwrap_or(host);
    if host.contains(['/', '?', '#', '[', ']', '\\'])
        || host.ends_with(':')
        || (scheme == "stun" && host.contains('@'))
    {
        return None;
    }
    let url = url::Url::parse(&format!("{scheme}://{host}")).ok()?;
    (url.has_host() && url.port() != Some(0)).then_some(url)
}

impl Settings {
    pub fn new(cfg: &Config) -> Result<Option<Self>> {
        ensure!(
            !cfg.rtc_adaptive || cfg.rtc_host.is_some(),
            "rtc_adaptive requires rtc_host"
        );
        let servers = cfg.ice_servers.as_deref().unwrap_or_default();
        if !cfg.webrtc.unwrap_or(false) {
            ensure!(
                servers.is_empty() && cfg.rtc_port_range.is_none() && !cfg.rtc_relay_only,
                "ICE settings require webrtc"
            );
            return Ok(None);
        }
        // Applications may link both ring and AWS-LC through different HTTP clients.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        }
        ensure!(cfg.trackers.unwrap_or(true), "WebRTC requires trackers");
        if let Some(ip) = cfg.rtc_host {
            ensure!(
                servers.is_empty(),
                "rtc_host supports only host ICE candidates"
            );
            ensure!(
                !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast(),
                "rtc_host requires a local unicast IPv4 address"
            );
            std::net::UdpSocket::bind((ip, 0)).context("cannot bind rtc_host")?;
        }
        ensure!(servers.len() <= 16, "too many ICE servers");
        ensure!(
            servers
                .iter()
                .filter(|url| url.starts_with("turn:"))
                .count()
                <= 2,
            "at most two TURN servers"
        );
        let mut urls = Vec::new();
        for server in servers {
            urls.push(ice_url(server).context("invalid or unsupported ICE server")?);
        }
        if let Some([first, last]) = cfg.rtc_port_range {
            ensure!(first > 1024 && first <= last, "invalid rtc_port_range");
        }
        ensure!(
            !cfg.rtc_relay_only || urls.iter().any(|u| u.scheme() == "turn"),
            "relay-only ICE requires TURN"
        );
        Ok(Some(Self {
            low_latency: cfg.low_latency,
            public_trackers_only: cfg.public_trackers_only,
            ports: cfg.rtc_port_range,
            relay_only: cfg.rtc_relay_only,
            servers: Arc::new(urls),
            host: cfg.rtc_host,
            adaptive: cfg.rtc_adaptive.then(Default::default),
            slots: Arc::new(Semaphore::new(64)),
        }))
    }

    pub fn window_stats(&self) -> Option<Value> {
        self.adaptive.as_ref().map(|stats| json!(&*stats.lock()))
    }

    pub fn backend(&self) -> &'static str {
        "rtc"
    }

    pub fn peer(&self, initiator: bool) -> Result<Peer> {
        Ok(Peer::open(
            self.host.context("missing IPv4 interface")?,
            initiator,
            self.slots.clone().try_acquire_owned()?,
            self.clone(),
        ))
    }
}

impl Peer {
    pub fn signal(&self) -> std::sync::Weak<Signals> {
        Arc::downgrade(&self.signal)
    }
    pub fn socket(self) -> Box<dyn network::Socket> {
        Box::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(options: Value) -> Result<Option<Settings>> {
        let mut options = options;
        options["root"] = json!("/tmp");
        Settings::new(&serde_json::from_value(options)?)
    }

    #[test]
    fn webrtc_is_opt_in_and_requires_trackers() {
        assert!(config(json!({})).unwrap().is_none());
        assert!(config(json!({"webrtc":true,"trackers":false})).is_err());
        assert!(config(json!({"webrtc":true,"rtc_relay_only":true})).is_err());
        for ports in [[1024, 1025], [26000, 25999]] {
            assert!(config(json!({"webrtc":true,"rtc_port_range":ports})).is_err());
        }
        assert!(config(json!({"ice_servers":["stun:localhost"]})).is_err());
        assert!(config(json!({"webrtc":true,"ice_servers":["stun:localhost:3478","turn:user:password@localhost:3478?transport=udp"]})).unwrap().is_some());
    }

    #[test]
    fn host_transport_is_explicit() {
        assert!(config(json!({"webrtc":true,"rtc_adaptive":true})).is_err());
        let options = json!({"webrtc":true,"rtc_host":"127.0.0.1"});
        assert_eq!(config(options).unwrap().unwrap().backend(), "rtc");
        assert_eq!(
            config(json!({"webrtc":true})).unwrap().unwrap().backend(),
            "rtc"
        );
        assert!(config(json!({"webrtc":true,"rtc_host":"0.0.0.0"})).is_err());
        assert!(
            config(json!({"webrtc":true,"rtc_host":"127.0.0.1","ice_servers":["stun:localhost"]}))
                .is_err()
        );
    }

    #[tokio::test]
    async fn host_transport_handles_backpressure_and_releases_slots() -> Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let settings =
            config(json!({"webrtc":true,"rtc_host":"127.0.0.1","rtc_adaptive":true}))?.unwrap();
        timeout(Duration::from_secs(10), async {
            let mut a = settings.peer(true)?;
            let mut b = settings.peer(false)?;
            let offer = a.local().await?;
            b.remote(&offer, true)?;
            let answer = b.local().await?;
            a.remote(&answer, false)?;
            let mut a = a.socket();
            let mut b = b.socket();
            let data: Vec<_> = (0..(2 * 1024 * 1024 + 17))
                .map(|i| (i % 251) as u8)
                .collect();
            let mut dest = vec![0; data.len()];
            tokio::try_join!(a.write_all(&data), b.read_exact(&mut dest))?;
            ensure!(data == dest, "payload mismatch");
            b.write_all(b"ok").await?;
            a.read_exact(&mut dest[..2]).await?;
            ensure!(&dest[..2] == b"ok");
            let stats = settings.window_stats().unwrap();
            assert!(stats["samples"].as_u64().unwrap() > 0);
            assert!(stats["last_ice_rtt_ms"].is_number(), "{stats}");
            drop((a, b));
            let _all = settings.slots.acquire_many(64).await?;
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

    #[test]
    fn reject_invalid_ice_urls() {
        for url in [
            "",
            "http://localhost",
            "stun:",
            "turn:localhost:65536",
            "stun:local\0host",
            "turns:localhost",
            "turn:localhost?transport=tcp",
        ] {
            assert!(ice_url(url).is_none());
        }
    }
}
