use super::*;
use str0m::{
    Candidate, Event, Input, Output, Rtc,
    channel::ChannelId,
    net::{Protocol, Receive},
};

pub struct Peer {
    rtc: Rtc,
    id: Option<ChannelId>,
    blocked: bool,
}
impl Peer {
    fn new(addr: SocketAddr) -> Result<Self> {
        let mut rtc = Rtc::new(Instant::now());
        rtc.add_local_candidate(Candidate::host(addr, "udp")?)
            .ok_or_else(|| anyhow::anyhow!("candidate rejected"))?;
        Ok(Self {
            rtc,
            id: None,
            blocked: false,
        })
    }
}
impl Endpoint for Peer {
    fn answer(addr: SocketAddr, offer: String) -> Result<(Self, String)> {
        str0m::crypto::from_feature_flags().install_process_default();
        let mut peer = Self::new(addr)?;
        let answer = peer
            .rtc
            .sdp_api()
            .accept_offer(str0m::change::SdpOffer::from_sdp_string(&offer)?)?;
        Ok((peer, answer.to_sdp_string()))
    }
    fn pair(a: SocketAddr, b: SocketAddr) -> Result<(Self, Self)> {
        str0m::crypto::from_feature_flags().install_process_default();
        let mut tx = Self::new(a)?;
        let mut rx = Self::new(b)?;
        let mut sdp = tx.rtc.sdp_api();
        sdp.add_channel("ztorrent".into());
        let (offer, pending) = sdp.apply().unwrap();
        let answer = rx.rtc.sdp_api().accept_offer(offer)?;
        tx.rtc.sdp_api().accept_answer(pending, answer)?;
        Ok((tx, rx))
    }
    fn drive(&mut self, socket: &UdpSocket, check: &mut Checker) -> Result<Instant> {
        loop {
            match self.rtc.poll_output()? {
                Output::Transmit(packet) => {
                    socket.send_to(&packet.contents, packet.destination)?;
                }
                Output::Event(Event::ChannelOpen(id, _)) => self.id = Some(id),
                Output::Event(Event::ChannelData(msg)) => check.accept(&msg.data)?,
                Output::Event(_) => {}
                Output::Timeout(t) => return Ok(t),
            }
        }
    }
    fn write(&mut self, data: &[u8]) -> Result<bool> {
        let Some(mut dc) = self.id.and_then(|id| self.rtc.channel(id)) else {
            return Ok(false);
        };
        self.blocked = dc.buffered_amount() > if self.blocked { LOW } else { HIGH };
        if self.blocked {
            return Ok(false);
        }
        Ok(dc.write(true, data)?)
    }
    fn input(&mut self, local: SocketAddr, src: SocketAddr, data: &[u8]) -> Result<()> {
        self.rtc.handle_input(Input::Receive(
            Instant::now(),
            Receive {
                proto: Protocol::Udp,
                source: src,
                destination: local,
                contents: data.try_into()?,
            },
        ))?;
        Ok(())
    }
    fn timeout(&mut self, now: Instant) -> Result<()> {
        self.rtc.handle_input(Input::Timeout(now))?;
        Ok(())
    }
}
