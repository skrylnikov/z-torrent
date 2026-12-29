//! Gather on the same UDP socket that will carry ICE checks and peer traffic.
use anyhow::{Result, bail, ensure};
use bytes::BytesMut;
use percent_encoding::percent_decode_str;
use rtc_stack::{
    crypto,
    ice::candidate::{
        candidate_relay::CandidateRelayConfig,
        candidate_server_reflexive::CandidateServerReflexiveConfig,
    },
    peer_connection::{
        RTCPeerConnection,
        transport::{CandidateConfig, RTCIceCandidate},
    },
    sansio::Protocol,
    shared::{TaggedBytesMut, TransportContext, TransportProtocol},
    turn::client::{Client, ClientConfig, Event},
};
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::{
    net::{UdpSocket, lookup_host},
    time::{sleep_until, timeout},
};
use url::Url;

pub(super) struct Relay {
    pub server: SocketAddr,
    pub addr: SocketAddr,
    pub client: Client,
}

pub(super) async fn flush(client: &mut Client, socket: &UdpSocket) -> Result<()> {
    while let Some(packet) = client.poll_write() {
        socket
            .send_to(&packet.message, packet.transport.peer_addr)
            .await?;
    }
    Ok(())
}

async fn request(socket: &UdpSocket, url: &Url) -> Result<Relay> {
    let local = socket.local_addr()?;
    let server = lookup_host((url.host_str().unwrap(), url.port().unwrap_or(3478)))
        .await?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| anyhow::anyhow!("no IPv4 ICE server"))?;
    let config = ClientConfig::default()
        .with_local_addr(local)
        .with_transport_protocol(TransportProtocol::UDP)
        .with_stun_serv_addr(server)
        .with_turn_serv_addr(server)
        .with_username(
            percent_decode_str(url.username())
                .decode_utf8()?
                .into_owned(),
        )
        .with_password(
            percent_decode_str(url.password().unwrap_or_default())
                .decode_utf8()?
                .into_owned(),
        );
    let mut client = Client::new(config, crypto::default_provider()?)?;
    if url.scheme() == "turn" {
        client.allocate(Instant::now())?;
    } else {
        client.send_binding_request(Instant::now())?;
    }
    let mut buf = [0; 4096];
    loop {
        flush(&mut client, socket).await?;
        if let Some(event) = client.poll_event() {
            let addr = match event {
                Event::BindingResponse(_, addr) | Event::AllocateResponse(_, addr) => addr,
                _ => bail!("ICE server rejected request"),
            };
            ensure!(addr.is_ipv4() && addr.port() != 0, "invalid ICE address");
            return Ok(Relay {
                server,
                addr,
                client,
            });
        }
        let deadline = client
            .poll_timeout()
            .ok_or_else(|| anyhow::anyhow!("ICE transaction ended"))?;
        tokio::select! {
            result=socket.recv_from(&mut buf)=>{
                let (n,from)=result?;
                if from==server {
                    client.handle_read(TaggedBytesMut::new(Instant::now(),TransportContext::new(local,from,TransportProtocol::UDP),BytesMut::from(&buf[..n])))?;
                }
            }
            _=sleep_until(deadline.into())=>client.handle_timeout(Instant::now())?,
        }
    }
}

pub(super) async fn gather(
    socket: &UdpSocket,
    servers: &[Url],
    pc: &mut RTCPeerConnection,
    relay_only: bool,
) -> Result<Option<Relay>> {
    let local = socket.local_addr()?;
    let mut relay = None;
    let mut mapped = relay_only;
    let end = tokio::time::Instant::now() + Duration::from_secs(8);
    for url in servers {
        let turn = url.scheme() == "turn";
        if (turn && relay.is_some()) || (!turn && mapped) {
            continue;
        }
        let remaining = end.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Ok(Ok(response)) =
            timeout(remaining.min(Duration::from_secs(2)), request(socket, url)).await
        else {
            tracing::debug!(scheme = url.scheme(), "ICE gathering failed");
            continue;
        };
        let addr = response.addr;
        let config = CandidateConfig::default()
            .with_network("udp".into())
            .with_address(addr.ip().to_string())
            .with_port(addr.port())
            .with_component(1);
        let candidate = if turn {
            relay = Some(response);
            CandidateRelayConfig::default()
                .with_base_config(config)
                .with_rel_addr(local.ip().to_string())
                .with_rel_port(local.port())
                .new_candidate_relay()?
        } else {
            mapped = true;
            if addr == local {
                continue;
            }
            CandidateServerReflexiveConfig::default()
                .with_base_config(config)
                .with_rel_addr(local.ip().to_string())
                .with_rel_port(local.port())
                .new_candidate_server_reflexive()?
        };
        pc.add_local_candidate(RTCIceCandidate::from(&candidate).to_json()?)?;
    }
    Ok(relay)
}

impl Relay {
    pub fn send(&mut self, packet: TaggedBytesMut) -> Result<()> {
        let peer = packet.transport.peer_addr;
        let mut relay = self.client.relay(self.addr)?;
        relay.create_permission(packet.now, peer)?;
        // ICE retransmits the initial check after the permission arrives.
        match relay.send_to(packet.now, &packet.message, peer) {
            Ok(()) | Err(rtc_stack::shared::error::Error::ErrNoPermission) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn receive(&mut self, packet: TaggedBytesMut, pc: &mut RTCPeerConnection) -> Result<()> {
        self.client.handle_read(packet)?;
        while let Some(event) = self.client.poll_event() {
            if let Event::DataIndicationOrChannelData(_, peer, data) = event {
                let transport = TransportContext::new(self.addr, peer, TransportProtocol::UDP);
                pc.handle_read(TaggedBytesMut::new(Instant::now(), transport, data))?;
            }
        }
        Ok(())
    }
}

#[tokio::test]
async fn local_stun_and_authenticated_turn() -> Result<()> {
    use rtc_stack::{
        stun::integrity::MessageIntegrity,
        turn::server::{Authenticator, Event as Action, Server, ServerConfig},
    };
    struct Local;
    impl Authenticator for Local {
        fn credential_key(&self, user: &str, realm: &str) -> Option<Vec<u8>> {
            MessageIntegrity::long_term_integrity_key(
                user.into(),
                realm.into(),
                "p@ss".into(),
                crypto::default_provider().ok()?.crypto(),
            )
            .ok()
        }
        fn allow_peer(&self, _: &str, peer: SocketAddr) -> bool {
            peer.ip().is_loopback()
        }
    }
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let addr = socket.local_addr()?;
    let relay = UdpSocket::bind("127.0.0.1:0").await?;
    let mut allocation = None;
    let mut server = Server::new(
        ServerConfig::default(),
        std::sync::Arc::new(Local),
        crypto::default_provider()?,
        Instant::now(),
    )?;
    let serve = async {
        let mut control = vec![0; 65536];
        let mut payload = vec![0; 65536];
        loop {
            tokio::select! {
                packet=socket.recv_from(&mut control)=>{
                    let (n,from)=packet?;
                    server.handle_datagram(Instant::now(),TransportContext::new(addr,from,TransportProtocol::UDP),&control[..n])?;
                }
                packet=relay.recv_from(&mut payload), if allocation.is_some()=>{
                    let (n,from)=packet?;
                    server.handle_peer_data(Instant::now(),allocation.unwrap(),from,&payload[..n])?;
                }
            }
            while let Some(action) = server.poll_event() {
                match action {
                    Action::AllocateRelay { allocation_id, .. } => {
                        allocation = Some(allocation_id);
                        server.complete_allocate(
                            Instant::now(),
                            allocation_id,
                            Ok(relay.local_addr()?),
                        )?;
                    }
                    Action::SendToClient {
                        transport, data, ..
                    } => {
                        socket.send_to(&data, transport.peer_addr).await?;
                    }
                    Action::SendToPeer { peer, data, .. } => {
                        ensure!(peer.ip().is_loopback());
                        relay.send_to(&data, peer).await?;
                    }
                    Action::ReleaseRelay { .. } => bail!("TURN allocation closed early"),
                    _ => {}
                }
            }
        }
    };
    // Keep the IP for TURN permissions but make the direct UDP port unreachable.
    fn block_host(sdp: String) -> String {
        let mut result = String::new();
        for line in sdp.lines() {
            if line.starts_with("a=candidate:") && line.contains(" typ host") {
                let mut fields: Vec<_> = line.split_ascii_whitespace().collect();
                fields[5] = "1";
                result.push_str(&fields.join(" "));
            } else {
                result.push_str(line);
            }
            result.push_str("\r\n");
        }
        result
    }
    let exchange = async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let client = UdpSocket::bind("127.0.0.1:0").await?;
        assert_eq!(
            request(&client, &Url::parse(&format!("stun://{addr}"))?)
                .await?
                .addr,
            client.local_addr()?
        );
        let mut settings = super::Settings {
            ports: None,
            relay_only: true,
            low_latency: false,
            public_trackers_only: false,
            servers: std::sync::Arc::new(vec![
                super::ice_url(&format!("turn:us%65r:p%40ss@{addr}")).unwrap(),
            ]),
            host: Some(std::net::Ipv4Addr::LOCALHOST),
            adaptive: None,
            slots: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
        };
        let mut a = settings.peer(true)?;
        settings.relay_only = false;
        settings.servers = Default::default();
        let mut b = settings.peer(false)?;
        let offer = a.local().await?;
        assert!(!offer.contains(" typ host") && !offer.contains(" typ srflx"));
        assert!(offer.contains(" typ relay "), "{offer}");
        b.remote(&offer, true)?;
        a.remote(&block_host(b.local().await?), false)?;
        a.write_all(b"hello").await?;
        let mut data = [0; 5];
        b.read_exact(&mut data).await?;
        assert_eq!(&data, b"hello");
        b.write_all(b"reply").await?;
        a.read_exact(&mut data).await?;
        assert_eq!(&data, b"reply");
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result=serve=>result,
        result=timeout(Duration::from_secs(8),exchange)=>result?,
    }
}
