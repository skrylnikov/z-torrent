use super::*;
use bytes::BytesMut;
use rtc::{
    data_channel::RTCDataChannelId,
    peer_connection::{
        RTCPeerConnection, RTCPeerConnectionBuilder,
        event::{RTCDataChannelEvent, RTCPeerConnectionEvent},
        message::RTCMessage,
        transport::{CandidateConfig, CandidateHostConfig, RTCIceCandidate},
    },
    sansio::Protocol,
    shared::{TaggedBytesMut, TransportContext, TransportProtocol},
};
pub struct Peer {
    rtc: RTCPeerConnection,
    id: Option<RTCDataChannelId>,
    blocked: bool,
    pub(super) high: usize,
}
impl Peer {
    fn new(addr: SocketAddr) -> Result<Self> {
        let mut rtc = RTCPeerConnectionBuilder::new().build(Instant::now())?;
        let config = CandidateConfig::default()
            .with_network("udp".into())
            .with_address(addr.ip().to_string())
            .with_port(addr.port())
            .with_component(1);
        let candidate = CandidateHostConfig::default()
            .with_base_config(config)
            .new_candidate_host()?;
        rtc.add_local_candidate(RTCIceCandidate::from(&candidate).to_json()?)?;
        Ok(Self {
            rtc,
            id: None,
            blocked: false,
            high: HIGH,
        })
    }
}
impl Endpoint for Peer {
    fn answer(addr: SocketAddr, offer: String) -> Result<(Self, String)> {
        let mut peer = Self::new(addr)?;
        let offer = rtc::peer_connection::sdp::RTCSessionDescription::offer(offer)?;
        peer.rtc.set_remote_description(Instant::now(), offer)?;
        let answer = peer.rtc.create_answer(None)?;
        peer.rtc
            .set_local_description(Instant::now(), answer.clone())?;
        Ok((peer, answer.sdp))
    }
    fn pair(a: SocketAddr, b: SocketAddr) -> Result<(Self, Self)> {
        let mut tx = Self::new(a)?;
        let mut rx = Self::new(b)?;
        tx.rtc.create_data_channel("ztorrent", None)?;
        let offer = tx.rtc.create_offer(None)?;
        tx.rtc
            .set_local_description(Instant::now(), offer.clone())?;
        rx.rtc.set_remote_description(Instant::now(), offer)?;
        let answer = rx.rtc.create_answer(None)?;
        rx.rtc
            .set_local_description(Instant::now(), answer.clone())?;
        tx.rtc.set_remote_description(Instant::now(), answer)?;
        Ok((tx, rx))
    }
    fn drive(&mut self, socket: &UdpSocket, check: &mut Checker) -> Result<Instant> {
        while let Some(packet) = self.rtc.poll_write() {
            socket.send_to(&packet.message, packet.transport.peer_addr)?;
        }
        while let Some(event) = self.rtc.poll_event() {
            if let RTCPeerConnectionEvent::OnDataChannel(RTCDataChannelEvent::OnOpen(id)) = event {
                self.id = Some(id)
            }
        }
        while let Some(msg) = self.rtc.poll_read() {
            if let RTCMessage::DataChannelMessage(_, data) = msg.message {
                check.accept(&data.data)?
            }
        }
        Ok(self
            .rtc
            .poll_timeout()
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(1)))
    }
    fn write(&mut self, data: &[u8]) -> Result<bool> {
        let Some(mut dc) = self.id.and_then(|id| self.rtc.data_channel(id)) else {
            return Ok(false);
        };
        self.blocked = dc.outstanding_bytes()
            > if self.blocked {
                self.high / 2
            } else {
                self.high
            };
        if self.blocked {
            return Ok(false);
        }
        dc.send(Instant::now(), BytesMut::from(data))?;
        Ok(true)
    }
    fn input(&mut self, local: SocketAddr, src: SocketAddr, data: &[u8]) -> Result<()> {
        self.rtc.handle_read(TaggedBytesMut::new(
            Instant::now(),
            TransportContext::new(local, src, TransportProtocol::UDP),
            BytesMut::from(data),
        ))?;
        Ok(())
    }
    fn timeout(&mut self, now: Instant) -> Result<()> {
        self.rtc.handle_timeout(now)?;
        Ok(())
    }
}
