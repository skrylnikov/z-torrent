//! WebTorrent uses libdatachannel for WebSockets and, by default, DataChannels.
//! The optional rtc backend changes only the managed peer transport.
#[cfg(feature = "webrtc-rtc")]
mod rust;
#[cfg(feature = "webrtc-rtc")]
mod window;
use super::*;
use crate::io as ffi;
use std::{
    io,
    os::fd::AsRawFd,
    pin::Pin,
    task::{Context as TaskContext, Poll, ready},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::UnixStream,
    sync::OwnedSemaphorePermit,
};

#[derive(Clone)]
pub(super) struct Settings {
    urls: Arc<Vec<u8>>,
    #[cfg(feature = "webrtc-rtc")]
    host: Option<std::net::Ipv4Addr>,
    #[cfg(feature = "webrtc-rtc")]
    adaptive: Option<Arc<parking_lot::Mutex<window::Metrics>>>,
    slots: Arc<Semaphore>,
}

// The bundled libjuice backend supports UDP TURN. Reject unsupported
// transports instead of silently falling back to host candidates.
fn valid_ice_url(server: &str) -> bool {
    if server.len() > 2048 || server.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, address)) = server.split_once(':') else {
        return false;
    };
    if !matches!(scheme, "stun" | "turn") {
        return false;
    }
    let host = address.strip_prefix("//").unwrap_or(address);
    let host = host.strip_suffix("?transport=udp").unwrap_or(host);
    if host.contains(['/', '?', '#', '[', ']', '\\']) || host.ends_with(':') {
        return false;
    }
    let Ok(url) = url::Url::parse(&format!("http://{host}")) else {
        return false;
    };
    url.has_host() && url.port() != Some(0) && (scheme == "turn" || !host.contains('@'))
}

impl Settings {
    pub fn new(cfg: &Config) -> Result<Option<Self>> {
        #[cfg(feature = "webrtc-rtc")]
        ensure!(
            !cfg.rtc_adaptive || cfg.rtc_host.is_some(),
            "rtc_adaptive requires rtc_host"
        );
        let servers = cfg.ice_servers.as_deref().unwrap_or_default();
        if !cfg.webrtc.unwrap_or(false) {
            ensure!(servers.is_empty(), "ice_servers requires webrtc");
            return Ok(None);
        }
        ensure!(cfg.trackers.unwrap_or(true), "WebRTC requires trackers");
        #[cfg(feature = "webrtc-rtc")]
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
        // NUL-separated URLs and an empty terminator, copied by the native constructor.
        let mut urls = Vec::new();
        for url in servers {
            ensure!(valid_ice_url(url), "invalid or unsupported ICE server");
            urls.extend_from_slice(url.as_bytes());
            urls.push(0);
        }
        urls.push(0);
        ensure!(
            unsafe { ffi::zt_io_ice_valid(urls.as_ptr()) } == 1,
            "invalid ICE server"
        );
        Ok(Some(Self {
            urls: Arc::new(urls),
            #[cfg(feature = "webrtc-rtc")]
            host: cfg.rtc_host,
            #[cfg(feature = "webrtc-rtc")]
            adaptive: cfg.rtc_adaptive.then(Default::default),
            slots: Arc::new(Semaphore::new(64)),
        }))
    }

    #[cfg(feature = "webrtc-rtc")]
    pub fn window_stats(&self) -> Option<Value> {
        self.adaptive.as_ref().map(|stats| json!(&*stats.lock()))
    }

    pub fn backend(&self) -> &'static str {
        #[cfg(feature = "webrtc-rtc")]
        if self.host.is_some() {
            return "rtc";
        }
        "libdatachannel"
    }

    pub fn peer(&self, initiator: bool) -> Result<Peer> {
        let permit = self.slots.clone().try_acquire_owned()?;
        #[cfg(feature = "webrtc-rtc")]
        if let Some(ip) = self.host {
            return Ok(Peer::Rust(rust::Channel::open(
                ip,
                initiator,
                permit,
                self.adaptive.clone(),
            )));
        }
        let mut channel = Channel::new(|fd| unsafe {
            ffi::zt_io_rtc_async(initiator.into(), self.urls.as_ptr(), fd)
        })?;
        channel.permit = Some(permit);
        Ok(Peer::Legacy(channel))
    }
}

pub(super) struct Handle(u64);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { ffi::zt_io_close(self.0) }
    }
}

pub(super) trait Signal: Send + Sync {
    fn candidate(&self, line: &str);
}

impl Signal for Handle {
    fn candidate(&self, line: &str) {
        if line.len() <= 4096
            && line.starts_with("candidate:")
            && !line.contains(['\0', '\r', '\n'])
        {
            unsafe {
                ffi::zt_io_candidate(self.0, line.as_ptr(), line.len());
            }
        }
    }
}

pub(super) enum Peer {
    Legacy(Channel),
    #[cfg(feature = "webrtc-rtc")]
    Rust(rust::Channel),
}

impl Peer {
    pub fn signal(&self) -> std::sync::Weak<dyn Signal> {
        match self {
            Self::Legacy(c) => Arc::downgrade(&c.handle) as std::sync::Weak<dyn Signal>,
            #[cfg(feature = "webrtc-rtc")]
            Self::Rust(c) => Arc::downgrade(&c.signal) as std::sync::Weak<dyn Signal>,
        }
    }

    pub async fn local(&mut self) -> Result<String> {
        match self {
            Self::Legacy(c) => c.local().await,
            #[cfg(feature = "webrtc-rtc")]
            Self::Rust(c) => c.local().await,
        }
    }

    pub fn remote(&self, sdp: &str, offer: bool) -> Result<()> {
        match self {
            Self::Legacy(c) => c.remote(sdp, offer),
            #[cfg(feature = "webrtc-rtc")]
            Self::Rust(c) => c.remote(sdp, offer),
        }
    }

    pub fn socket(self) -> Box<dyn network::Socket> {
        match self {
            Self::Legacy(c) => Box::new(c),
            #[cfg(feature = "webrtc-rtc")]
            Self::Rust(c) => Box::new(c),
        }
    }
}

pub(super) struct Channel {
    pub handle: Arc<Handle>,
    wake: UnixStream,
    permit: Option<OwnedSemaphorePermit>,
}

impl Channel {
    fn new(open: impl FnOnce(i32) -> u64) -> Result<Self> {
        let (wake, send) = UnixStream::pair()?;
        // The adapter duplicates the descriptor before returning.
        let h = open(send.as_raw_fd());
        ensure!(h != 0, "could not open WebRTC transport");
        Ok(Self {
            handle: Arc::new(Handle(h)),
            wake,
            permit: None,
        })
    }

    fn poll_io(
        &mut self,
        cx: &mut TaskContext<'_>,
        mut operation: impl FnMut(u64) -> i32,
    ) -> Poll<io::Result<usize>> {
        loop {
            match operation(self.handle.0) {
                -4 => {
                    let mut buf = [0; 32];
                    let mut signal = ReadBuf::new(&mut buf);
                    ready!(Pin::new(&mut self.wake).poll_read(cx, &mut signal))?;
                    if signal.filled().is_empty() {
                        return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
                    }
                }
                n if n >= 0 => return Poll::Ready(Ok(n as usize)),
                _ => return Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into())),
            }
        }
    }

    pub async fn tracker(url: &str) -> Result<Self> {
        let mut socket =
            Self::new(|fd| unsafe { ffi::zt_io_ws_async(url.as_ptr(), url.len(), fd) })?;
        std::future::poll_fn(|cx| socket.poll_io(cx, |h| unsafe { ffi::zt_io_ready(h) })).await?;
        Ok(socket)
    }

    pub async fn local(&mut self) -> Result<String> {
        let mut buf = vec![0; 65536];
        let n = std::future::poll_fn(|cx| {
            self.poll_io(cx, |h| unsafe {
                ffi::zt_io_local(h, buf.as_mut_ptr(), buf.len())
            })
        })
        .await?;
        buf.truncate(n);
        Ok(String::from_utf8(buf)?)
    }

    pub fn remote(&self, sdp: &str, offer: bool) -> Result<()> {
        ensure!(
            unsafe { ffi::zt_io_remote(self.handle.0, sdp.as_ptr(), sdp.len(), offer.into()) } == 0,
            "invalid SDP"
        );
        Ok(())
    }

    pub fn announce(&self, msg: Value) -> Result<()> {
        let data = serde_json::to_vec(&msg)?;
        ensure!(
            unsafe { ffi::zt_io_ws_send(self.handle.0, data.as_ptr(), data.len()) } == 0,
            "tracker send failed"
        );
        Ok(())
    }

    pub async fn receive(&mut self, buf: &mut [u8]) -> Result<Value> {
        let n = std::future::poll_fn(|cx| {
            self.poll_io(cx, |h| unsafe {
                ffi::zt_io_ws_read(h, buf.as_mut_ptr(), buf.len())
            })
        })
        .await?;
        Ok(serde_json::from_slice(&buf[..n])?)
    }
}

impl AsyncRead for Channel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let data = buf.initialize_unfilled_to(buf.remaining().min(BLOCK));
        let n = ready!(self.poll_io(cx, |h| unsafe {
            ffi::zt_io_read_some(h, data.as_mut_ptr(), data.len()) as i32
        }))?;
        buf.advance(n);
        Poll::Ready(Ok(()))
    }
}
impl AsyncWrite for Channel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        // One message per attempt so backpressure never replays a partial send.
        self.poll_io(cx, |h| unsafe {
            ffi::zt_io_send_some(h, buf.as_ptr(), buf.len())
        })
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}
impl network::Socket for Channel {
    fn transport(&self) -> &'static str {
        "webrtc"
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
        assert!(config(json!({"ice_servers":["stun:localhost"]})).is_err());
        assert!(config(json!({"webrtc":true,"ice_servers":["stun:localhost:3478","turn:user:password@localhost:3478?transport=udp"]})).unwrap().is_some());
    }

    #[cfg(feature = "webrtc-rtc")]
    #[test]
    fn host_transport_is_explicit() {
        assert!(config(json!({"webrtc":true,"rtc_adaptive":true})).is_err());
        let options = json!({"webrtc":true,"rtc_host":"127.0.0.1"});
        assert_eq!(config(options).unwrap().unwrap().backend(), "rtc");
        assert_eq!(
            config(json!({"webrtc":true})).unwrap().unwrap().backend(),
            "libdatachannel"
        );
        assert!(config(json!({"webrtc":true,"rtc_host":"0.0.0.0"})).is_err());
        assert!(
            config(json!({"webrtc":true,"rtc_host":"127.0.0.1","ice_servers":["stun:localhost"]}))
                .is_err()
        );
    }

    #[cfg(feature = "webrtc-rtc")]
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
            assert!(!valid_ice_url(url));
        }
    }
}
