//! libdatachannel owns ICE, SCTP and the bounded inbox. The Unix socket
//! carries only wakeups. All operations on a channel share one Tokio task.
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
        let servers = cfg.ice_servers.as_deref().unwrap_or_default();
        if !cfg.webrtc.unwrap_or(false) {
            ensure!(servers.is_empty(), "ice_servers requires webrtc");
            return Ok(None);
        }
        ensure!(cfg.trackers.unwrap_or(true), "WebRTC requires trackers");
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
            slots: Arc::new(Semaphore::new(64)),
        }))
    }

    pub fn peer(&self, initiator: bool) -> Result<Channel> {
        let permit = self.slots.clone().try_acquire_owned()?;
        let mut channel = Channel::new(|fd| unsafe {
            ffi::zt_io_rtc_async(initiator.into(), self.urls.as_ptr(), fd)
        })?;
        channel.permit = Some(permit);
        Ok(channel)
    }
}

pub(super) struct Handle(u64);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { ffi::zt_io_close(self.0) }
    }
}

impl Handle {
    pub fn candidate(&self, line: &str) {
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
        let n = buf.len().min(16 << 10);
        ready!(self.poll_io(cx, |h| unsafe { ffi::zt_io_send(h, buf.as_ptr(), n) }))?;
        Poll::Ready(Ok(n))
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
