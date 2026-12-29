//! A single Tokio task owns the Sans-I/O state and its UDP socket.
//! Signaling never waits on the torrent's payload queue.
use super::{
    network,
    window::{HIGH, Window},
};
use anyhow::{Context, Result, bail, ensure};
use bytes::BytesMut;
use rtc_stack::{
    peer_connection::{
        RTCPeerConnectionBuilder,
        configuration::setting_engine::SettingEngineBuilder,
        event::{RTCDataChannelEvent as Dc, RTCPeerConnectionEvent as Event},
        message::RTCMessage,
        sdp::RTCSessionDescription as Sdp,
        state::RTCPeerConnectionState as State,
        transport::{CandidateConfig, CandidateHostConfig, RTCIceCandidate, RTCIceCandidateInit},
    },
    sansio::Protocol,
    shared::{TaggedBytesMut, TransportContext, TransportProtocol},
};
use std::{
    io,
    net::Ipv4Addr,
    pin::Pin,
    sync::Arc,
    task::{Context as Cx, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream, ReadBuf},
    net::UdpSocket,
    sync::{OwnedSemaphorePermit, mpsc, oneshot},
};
const FRAME: usize = 65536;

pub(in crate::session::native) struct Channel {
    pub(super) signal: Arc<Signals>,
    local: oneshot::Receiver<String>,
    stream: DuplexStream,
    task: tokio::task::JoinHandle<()>,
}
pub(in crate::session::native) struct Signals(mpsc::Sender<Command>);
enum Command {
    Remote(String, bool),
    Candidate(String),
}

fn ipv4_udp(line: &str) -> bool {
    let mut fields = line.split_ascii_whitespace();
    fields.nth(2).is_some_and(|s| s.eq_ignore_ascii_case("udp"))
        && fields.nth(1).is_some_and(|s| s.parse::<Ipv4Addr>().is_ok())
}
impl Signals {
    pub fn candidate(&self, line: &str) {
        if line.len() <= 4096
            && line.starts_with("candidate:")
            && !line.contains(['\0', '\r', '\n'])
            && ipv4_udp(line)
        {
            let _ = self.0.try_send(Command::Candidate(line.to_owned()));
        }
    }
}
impl Channel {
    pub(super) fn open(
        ip: Ipv4Addr,
        initiator: bool,
        permit: OwnedSemaphorePermit,
        settings: super::Settings,
    ) -> Self {
        let (stream, worker) = tokio::io::duplex(HIGH);
        let (tx, rx) = mpsc::channel(32);
        let (send, local) = oneshot::channel();
        let task = tokio::spawn(async move {
            let _permit = permit;
            if let Err(e) = run(ip, initiator, worker, send, rx, settings).await {
                tracing::debug!(error=%e,"rtc peer stopped");
            }
        });
        Self {
            signal: Arc::new(Signals(tx)),
            local,
            stream,
            task,
        }
    }
    pub(in crate::session::native) fn remote(&self, sdp: &str, offer: bool) -> Result<()> {
        ensure!(
            !sdp.is_empty() && sdp.len() <= 65536 && !sdp.contains('\0'),
            "invalid SDP"
        );
        let mut filtered = String::new();
        for line in sdp.lines() {
            if let Some(candidate) = line.strip_prefix("a=candidate:")
                && !ipv4_udp(candidate)
            {
                continue;
            }
            filtered.push_str(line);
            filtered.push_str("\r\n");
        }
        self.signal
            .0
            .try_send(Command::Remote(filtered, offer))
            .map_err(|_| anyhow::anyhow!("rtc signaling closed"))
    }
    pub(in crate::session::native) async fn local(&mut self) -> Result<String> {
        Ok((&mut self.local).await?)
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl network::Socket for Channel {
    fn transport(&self) -> &'static str {
        "webrtc"
    }
}
impl AsyncRead for Channel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}
impl AsyncWrite for Channel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Cx<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Cx<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

async fn run(
    ip: Ipv4Addr,
    initiator: bool,
    stream: DuplexStream,
    local: oneshot::Sender<String>,
    mut commands: mpsc::Receiver<Command>,
    options: super::Settings,
) -> Result<()> {
    let socket = if let Some([first, last]) = options.ports {
        let ports: Vec<_> = (first..=last)
            .map(|p| std::net::SocketAddr::from((ip, p)))
            .collect();
        UdpSocket::bind(ports.as_slice()).await?
    } else {
        UdpSocket::bind((ip, 0)).await?
    };
    let addr = socket.local_addr()?;
    // Keep checking past rtc's two-second relay nomination delay.
    let settings = SettingEngineBuilder::new()
        .with_ice_connection_attempts(Some(Duration::from_millis(100)), Some(45))
        .build();
    let mut pc = RTCPeerConnectionBuilder::new()
        .with_setting_engine(settings)
        .build(Instant::now())?;
    let config = CandidateConfig::default()
        .with_network("udp".into())
        .with_address(ip.to_string())
        .with_port(addr.port())
        .with_component(1);
    let candidate = CandidateHostConfig::default()
        .with_base_config(config)
        .new_candidate_host()?;
    if !options.relay_only {
        pc.add_local_candidate(RTCIceCandidate::from(&candidate).to_json()?)?;
    }
    let mut relay =
        super::ice::gather(&socket, &options.servers, &mut pc, options.relay_only).await?;
    ensure!(
        !options.relay_only || relay.is_some(),
        "TURN relay unavailable"
    );
    // Keep early ICE packets in the socket until we have the remote credentials.
    // The tracker queues the description before forwarding trickle candidates.
    let remote = async {
        let Some(Command::Remote(text, offer)) = commands.recv().await else {
            bail!("missing remote SDP")
        };
        ensure!(offer != initiator, "wrong SDP type");
        if offer {
            Sdp::offer(text).context("invalid offer")
        } else {
            Sdp::answer(text).context("invalid answer")
        }
    };
    if initiator {
        pc.create_data_channel("ztorrent", None)?;
        let offer = pc.create_offer(None)?;
        pc.set_local_description(Instant::now(), offer.clone())?;
        if local.send(offer.sdp).is_err() {
            return Ok(());
        }
        let answer = remote.await?;
        pc.set_remote_description(Instant::now(), answer)?;
    } else {
        let offer = remote.await?;
        pc.set_remote_description(Instant::now(), offer)?;
        let answer = pc.create_answer(None)?;
        pc.set_local_description(Instant::now(), answer.clone())?;
        if local.send(answer.sdp).is_err() {
            return Ok(());
        }
    }
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut input = vec![0; FRAME];
    let mut output = vec![0; FRAME];
    let mut pending = BytesMut::new();
    let mut channel = None;
    let mut blocked = false;
    let mut window = options.adaptive.map(|metrics| (Window::default(), metrics));
    let mut limit = FRAME;
    loop {
        while let Some(packet) = pc.poll_write() {
            if let Some(r) = &mut relay
                && packet.transport.local_addr == r.addr
            {
                r.send(packet)?;
                continue;
            }
            socket
                .send_to(&packet.message, packet.transport.peer_addr)
                .await?;
        }
        if let Some(r) = &mut relay {
            super::ice::flush(&mut r.client, &socket).await?;
        }
        while let Some(event) = pc.poll_event() {
            match event {
                Event::OnDataChannel(Dc::OnOpen(id)) => {
                    ensure!(channel.is_none(), "unexpected additional data channel");
                    let dc = pc.data_channel(id).context("missing channel")?;
                    ensure!(
                        dc.ordered()
                            && dc.max_retransmits().is_none()
                            && dc.max_packet_life_time().is_none(),
                        "reliable ordered data channel required"
                    );
                    if let Some(max) = pc
                        .sctp()
                        .and_then(|s| s.max_message_size())
                        .filter(|&n| n > 0)
                    {
                        limit = FRAME.min(max as usize)
                    }
                    channel = Some(id);
                }
                Event::OnDataChannel(Dc::OnClose(_) | Dc::OnError(_))
                | Event::OnConnectionStateChangeEvent(State::Closed | State::Failed) => {
                    return Ok(());
                }
                _ => {}
            }
        }
        if pending.is_empty()
            && let Some(message) = pc.poll_read()
        {
            let RTCMessage::DataChannelMessage(id, data) = message.message else {
                bail!("unexpected media")
            };
            ensure!(
                Some(id) == channel && !data.is_string && !data.data.is_empty(),
                "invalid channel data"
            );
            pending = data.data;
        }
        if let Some(id) = channel {
            let outstanding = pc
                .data_channel(id)
                .context("channel closed")?
                .outstanding_bytes();
            let high = match &mut window {
                Some((w, metrics)) => w.update(&mut pc, Instant::now(), outstanding, metrics),
                None => HIGH,
            };
            blocked = outstanding > if blocked { high / 2 } else { high };
        }
        let protocol_deadline = pc
            .poll_timeout()
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(30));
        let until = window
            .as_ref()
            .and_then(|(w, _)| w.deadline())
            .map_or(protocol_deadline, |idle| idle.min(protocol_deadline));
        let relay_deadline = relay.as_mut().and_then(|r| r.client.poll_timeout());
        let until = relay_deadline.map_or(until, |d| d.min(until));
        tokio::select! {
            command = commands.recv() => match command {
                None => return Ok(()),
                Some(Command::Remote(..)) => bail!("unexpected second SDP"),
                Some(Command::Candidate(line)) => {
                    let candidate = RTCIceCandidateInit::default().with_candidate(line);
                    let _ = pc.add_remote_candidate(candidate);
                }
            },
            result = reader.read(&mut output[..limit]), if channel.is_some() && !blocked => {
                let n = result?;
                if n == 0 { return Ok(()) }
                let mut dc = pc.data_channel(channel.context("channel not open")?).context("channel closed")?;
                let now = Instant::now();
                dc.send(now, BytesMut::from(&output[..n]))?;
                if let Some((w,_)) = &mut window { w.sent(now, n); }
            },
            result = writer.write(&pending), if !pending.is_empty() => {
                let _ = pending.split_to(result?);
            },
            // Stop feeding the stack's receive queue while the torrent reader is stalled.
            packet = socket.recv_from(&mut input), if pending.is_empty() => {
                let (n, from) = packet?;
                let transport = TransportContext::new(addr, from, TransportProtocol::UDP);
                let packet = TaggedBytesMut::new(Instant::now(), transport, BytesMut::from(&input[..n]));
                if let Some(r) = &mut relay && from == r.server {
                    if let Err(err) = r.receive(packet, &mut pc) {
                        tracing::trace!(%err, "discarded TURN datagram");
                    }
                } else if let Err(err) = pc.handle_read(packet) {
                    tracing::trace!(%err, "discarded rtc datagram");
                }
            },
            _ = tokio::time::sleep_until(until.into()) => {
                let now = Instant::now();
                if let Some(r)=&mut relay && relay_deadline.is_some_and(|d|now>=d) {
                    r.client.handle_timeout(now)?;
                }
                if now >= protocol_deadline { pc.handle_timeout(now)?; }
            },
        }
    }
}
