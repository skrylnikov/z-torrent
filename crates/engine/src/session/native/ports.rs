//! Optional, independently renewed router leases for the desktop peer listener.
use super::*;
use std::net::{IpAddr, Ipv4Addr};
use tokio::{net::UdpSocket, sync::watch};
use url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortMapping {
    #[default]
    Off,
    Searching,
    NatPmp,
    Upnp,
    NoRouter,
    Refused,
}

pub(super) fn external(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_documentation()
                && !v.is_multicast()
                && v.octets()[0] != 0
                && v.octets()[0] < 240
                && !(v.octets()[0] == 100 && (64..128).contains(&v.octets()[1]))
        }
        IpAddr::V6(v) => v.segments()[0] & 0xe000 == 0x2000 && v.segments()[..2] != [0x2001, 0xdb8],
    }
}

fn local_url(url: &Url, host: Ipv4Addr) -> bool {
    host.is_private()
        && url.scheme() == "http"
        && url.host() == Some(url::Host::Ipv4(host))
        && url.username().is_empty()
        && url.password().is_none()
}

fn service(xml: &str, location: &Url, host: Ipv4Addr) -> Option<(Url, String)> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants()
        .filter(|n| n.has_tag_name("service"))
        .find_map(|node| {
            let field = |tag: &str| {
                node.children()
                    .find(|c| c.has_tag_name(tag))?
                    .text()
                    .map(str::trim)
            };
            let kind = field("serviceType")?;
            if !matches!(
                kind.strip_prefix("urn:schemas-upnp-org:service:")?,
                "WANIPConnection:1" | "WANIPConnection:2" | "WANPPPConnection:1"
            ) {
                return None;
            }
            let url = location.join(field("controlURL")?).ok()?;
            local_url(&url, host).then(|| (url, kind.to_owned()))
        })
}

struct Gateway {
    client: reqwest::Client,
    url: Url,
    kind: String,
    local: Ipv4Addr,
}

impl Gateway {
    async fn discover(expected: Option<Ipv4Addr>) -> Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        socket.set_multicast_ttl_v4(1)?;
        let search = librqbit_upnp::make_ssdp_search_request(librqbit_upnp::SSDP_SEARCH_ROOT_ST);
        socket
            .send_to(search.as_bytes(), (Ipv4Addr::new(239, 255, 255, 250), 1900))
            .await?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()?;
        let mut buf = [0; 4096];
        loop {
            let (len, from) = socket.recv_from(&mut buf).await?;
            let IpAddr::V4(host) = from.ip() else {
                continue;
            };
            if expected.is_some_and(|ip| ip != host) || !host.is_private() {
                continue;
            }
            let Ok(reply) = librqbit_upnp::parse_upnp_discover_response(&buf[..len], from) else {
                continue;
            };
            let location = reply.location;
            if !local_url(&location, host) {
                continue;
            }
            let Ok(mut response) = client.get(location.clone()).send().await else {
                continue;
            };
            if !response.status().is_success() {
                continue;
            }
            let mut xml = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                ensure!(
                    xml.len() + chunk.len() <= 512 * 1024,
                    "oversized device description"
                );
                xml.extend_from_slice(&chunk);
            }
            let Some((url, kind)) = service(std::str::from_utf8(&xml)?, &location, host) else {
                continue;
            };
            socket.connect(from).await?;
            let IpAddr::V4(local) = socket.local_addr()?.ip() else {
                continue;
            };
            return Ok(Self {
                client,
                url,
                kind,
                local,
            });
        }
    }

    async fn change(&self, port: u16, udp: bool, add: bool) -> Result<()> {
        let kind = &self.kind;
        let protocol = if udp { "UDP" } else { "TCP" };
        let action = if add {
            "AddPortMapping"
        } else {
            "DeletePortMapping"
        };
        let details = if add {
            format!(
                "<NewInternalPort>{port}</NewInternalPort><NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Z-Torrent</NewPortMappingDescription><NewLeaseDuration>120</NewLeaseDuration>",
                self.local
            )
        } else {
            String::new()
        };
        let body = format!(
            r#"<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{kind}"><NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>{protocol}</NewProtocol>{details}</u:{action}></s:Body></s:Envelope>"#
        );
        let result = self
            .client
            .post(self.url.clone())
            .header("Content-Type", "text/xml; charset=utf-8")
            .header("SOAPAction", format!(r#""{kind}#{action}""#))
            .body(body)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;
        let response = format!("{action}Response");
        ensure!(
            roxmltree::Document::parse(&result)?
                .descendants()
                .any(|n| n.has_tag_name(response.as_str())),
            "unexpected router reply"
        );
        Ok(())
    }
}

pub(super) async fn run(
    port: u16,
    udp: bool,
    status: watch::Sender<PortMapping>,
    cancel: &CancellationToken,
) {
    let stop = async {
        tokio::select! {_=status.closed()=>(),_=cancel.cancelled()=>()}
    };
    tokio::pin!(stop);
    let op = if udp { 1 } else { 2 };
    loop {
        let gateway = tokio::task::spawn_blocking(nat_pmp::gateway)
            .await
            .ok()
            .and_then(Result::ok)
            .filter(Ipv4Addr::is_private);
        if let Some(ip) = gateway {
            let result =
                tokio::select! {_=&mut stop=>return,r=nat_pmp::Leases::fixed(ip,port,op)=>r};
            if let Ok((lease, mut seconds)) = result {
                status.send_replace(PortMapping::NatPmp);
                loop {
                    let renew = async {
                        tokio::time::sleep(Duration::from_millis(
                            u64::from(seconds.min(3600)) * 500,
                        ))
                        .await;
                        lease.map(op, port).await
                    };
                    match tokio::select! {_=&mut stop=>return,r=renew=>r} {
                        Ok((p, t)) if p == port => seconds = t,
                        _ => break,
                    }
                }
                status.send_replace(PortMapping::Searching);
            }
        }
        let discovery = timeout(Duration::from_secs(6), Gateway::discover(gateway));
        if let Ok(Ok(router)) = tokio::select! {_=&mut stop=>return,r=discovery=>r} {
            while router.change(port, udp, true).await.is_ok() {
                status.send_replace(PortMapping::Upnp);
                tokio::select! {
                    _=&mut stop=>{let _=router.change(port,udp,false).await;return}
                    _=tokio::time::sleep(Duration::from_secs(60))=>()
                }
            }
            status.send_replace(PortMapping::Refused);
        } else {
            status.send_replace(PortMapping::NoRouter);
        }
        tokio::select! {_=&mut stop=>return,_=tokio::time::sleep(Duration::from_secs(60))=>()}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_router_control() {
        let host = Ipv4Addr::new(192, 168, 1, 1);
        let url = Url::parse("http://192.168.1.1:5000/root.xml").unwrap();
        let xml = "<service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:2</serviceType><controlURL>/control</controlURL></service>";
        assert_eq!(service(xml, &url, host).unwrap().0.path(), "/control");
        assert!(service(&xml.replace("/control", "http://127.0.0.1/"), &url, host).is_none());
        assert!(!external("::ffff:192.168.1.3".parse().unwrap()));
        assert!(!external("100.70.1.3".parse().unwrap()));
    }

    #[tokio::test]
    async fn upnp_protocols_and_cleanup() -> Result<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mock = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let router = Gateway {
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()?,
            url: Url::parse(&format!("http://{}/service", mock.local_addr()?))?,
            kind: "urn:schemas-upnp-org:service:WANIPConnection:1".into(),
            local: Ipv4Addr::LOCALHOST,
        };
        let server = tokio::spawn(async move {
            for protocol in ["TCP", "UDP"] {
                for action in ["AddPortMapping", "DeletePortMapping"] {
                    let (mut socket, _) = mock.accept().await?;
                    let mut request = Vec::new();
                    while !request.ends_with(b"</s:Envelope>") {
                        ensure!(request.len() < 8192 && socket.read_buf(&mut request).await? > 0);
                    }
                    let data = std::str::from_utf8(&request)?;
                    assert!(data.contains(&format!("<NewProtocol>{protocol}</NewProtocol>")));
                    assert!(data.contains(&format!("#{action}")));
                    assert!(data.contains("<NewExternalPort>63179</NewExternalPort>"));
                    if action == "AddPortMapping" {
                        assert!(data.contains("<NewInternalPort>63179</NewInternalPort>"));
                        assert!(data.contains("<NewLeaseDuration>120</NewLeaseDuration>"));
                    }
                    let body = format!("<{action}Response/>");
                    socket.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        for udp in [false, true] {
            router.change(63179, udp, true).await?;
            router.change(63179, udp, false).await?;
        }
        server.await??;
        Ok(())
    }
}
