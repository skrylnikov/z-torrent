// Adapted for Z-Torrent from librqbit-tracker-comms 9.1.0 (Apache-2.0).
use super::super::api::{TrackerFailure, TrackerState};
use std::collections::HashSet;
use std::net::SocketAddr;
use std::net::SocketAddrV4;
use std::net::SocketAddrV6;
use std::time::Duration;

use anyhow::Context;
use anyhow::bail;
use backon::Retryable;
use backon::{BackoffBuilder, ExponentialBuilder};
use futures::StreamExt;
use futures::stream::BoxStream;
use futures::stream::FuturesUnordered;
use tracing::Instrument;
use tracing::debug;
use tracing::debug_span;
use tracing::trace;
use tracing::trace_span;
use url::Url;

use super::tracker_comms_http;
use super::tracker_comms_udp;
use super::tracker_comms_udp::UdpTrackerClient;
use librqbit_core::hash_id::Id20;

#[derive(Debug)]
struct AnnounceError(TrackerFailure);
impl std::fmt::Display for AnnounceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "announce failed ({:?})", self.0)
    }
}
impl std::error::Error for AnnounceError {}

#[derive(Clone)]
pub(crate) struct TrackerHttp {
    pub seed_requests: std::sync::Arc<tokio::sync::Semaphore>,
    pub preferences: Option<std::sync::Arc<hickory_resolver::TokioResolver>>,
    pub default: reqwest::Client,
    pub families: Option<[reqwest::Client; 2]>,
}

pub struct TrackerComms {
    retries: std::sync::Arc<super::Retries>,
    public_only: bool,
    info_hash: Id20,
    peer_id: Id20,
    stats: Box<dyn TorrentStatsProvider>,
    force_tracker_interval: Option<Duration>,
    tx: Sender,
    // This MUST be set as trackers don't work with 0 port.
    announce_port: u16,
    http: TrackerHttp,
    key: u32,
}

#[derive(Default)]
pub enum TrackerCommsStatsState {
    #[default]
    None,
    Live,
}

#[derive(Default)]
pub struct TrackerCommsStats {
    pub partial_seed: bool,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub torrent_state: TrackerCommsStatsState,
}

impl TrackerCommsStats {
    pub fn get_left_to_download_bytes(&self) -> u64 {
        let total = self.total_bytes;
        let down = self.downloaded_bytes;
        if total >= down {
            return total - down;
        }
        0
    }

    pub fn is_completed(&self) -> bool {
        self.downloaded_bytes >= self.total_bytes
    }
}

pub trait TorrentStatsProvider: Send + Sync {
    fn get(&self) -> TrackerCommsStats;
    fn external_ip(&self, _ip: std::net::IpAddr) {}
    fn report(&self, _url: &Url, _success: TrackerState) {}
}

impl TorrentStatsProvider for () {
    fn get(&self) -> TrackerCommsStats {
        Default::default()
    }
}

type Sender = tokio::sync::mpsc::Sender<SocketAddr>;

#[derive(Clone, Copy, Debug)]
enum UdpTrackerResolveResult {
    One(SocketAddr),
    Two(SocketAddrV4, SocketAddrV6),
}

async fn udp_tracker_to_socket_addrs(
    client: &UdpTrackerClient,
    host: url::Host<&str>,
    port: u16,
    public_only: bool,
) -> anyhow::Result<UdpTrackerResolveResult> {
    let res = match host {
        url::Host::Domain(name) => {
            // Use the first IPv4 and the first IPv6 addresses only.

            let mut v4: Option<SocketAddrV4> = None;
            let mut v6: Option<SocketAddrV6> = None;
            for addr in tokio::net::lookup_host((name, port))
                .await
                .with_context(|| format!("error looking up hostname {name}"))?
            {
                if !client.supports(addr)
                    || (public_only && !super::super::ports::external(addr.ip()))
                {
                    continue;
                }
                match (v4, v6, addr) {
                    (None, _, SocketAddr::V4(addr)) => v4 = Some(addr),
                    (_, None, SocketAddr::V6(addr)) => v6 = Some(addr),
                    _ => continue,
                }
            }
            let res = match (v4, v6) {
                (Some(v4), Some(v6)) => UdpTrackerResolveResult::Two(v4, v6),
                (Some(v4), None) => UdpTrackerResolveResult::One(v4.into()),
                (None, Some(v6)) => UdpTrackerResolveResult::One(v6.into()),
                _ => anyhow::bail!("zero addresses returned looking up {name}"),
            };
            trace!(?res, "resolved");
            res
        }
        url::Host::Ipv4(addr) => UdpTrackerResolveResult::One((addr, port).into()),
        url::Host::Ipv6(addr) => UdpTrackerResolveResult::One((addr, port).into()),
    };
    if let UdpTrackerResolveResult::One(addr) = res
        && !client.supports(addr)
    {
        bail!("tracker address family does not match listener");
    }
    Ok(res)
}

impl TrackerComms {
    // TODO: fix too many args
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        info_hash: Id20,
        peer_id: Id20,
        trackers: HashSet<Url>,
        stats: Box<dyn TorrentStatsProvider>,
        force_interval: Option<Duration>,
        announce_port: u16,
        http: TrackerHttp,
        udp_client: UdpTrackerClient,
        public_only: bool,
        retries: std::sync::Arc<super::Retries>,
    ) -> Option<BoxStream<'static, SocketAddr>> {
        if trackers.is_empty() {
            debug!(?info_hash, "trackers list is empty");
            return None;
        }

        tracing::trace!(?trackers);

        let (tx, mut rx) = tokio::sync::mpsc::channel::<SocketAddr>(16);

        let monitor = async move {
            let comms = Self {
                info_hash,
                peer_id,
                stats,
                force_tracker_interval: force_interval,
                tx,
                announce_port,
                http,
                public_only,
                retries,
                key: rand::random(),
            };
            let mut futures = FuturesUnordered::new();
            for tracker in trackers {
                futures.push(comms.add_tracker(tracker, &udp_client));
            }
            while let Some(result) = futures.next().await {
                if let Err(e) = result {
                    debug!("error: {e}");
                }
            }
        };
        Some(
            futures::stream::poll_fn(move |cx| rx.poll_recv(cx))
                .take_until(monitor)
                .boxed(),
        )
    }

    async fn add_tracker(&self, original: Url, client: &UdpTrackerClient) -> anyhow::Result<()> {
        let Some(url) =
            super::preferences::endpoint(self.http.preferences.as_deref(), &original, true).await
        else {
            self.stats
                .report(&original, TrackerState::Failed(TrackerFailure::Rejected));
            return Ok(());
        };
        // Rotation and retry policy use the metainfo URL even after BEP 34 repair.
        let span =
            debug_span!(parent: None, "tracker", tracker = %url, info_hash = ?self.info_hash);
        match url.scheme() {
            "udp" => {
                self.task_single_tracker_monitor_udp(&original, url, client.clone())
                    .instrument(span)
                    .await
            }
            "http" | "https" => {
                self.task_single_tracker_monitor_http(&original, url)
                    .instrument(span)
                    .await
            }
            _ => bail!("unsupported tracker protocol"),
        }
    }

    async fn task_single_tracker_monitor_http(
        &self,
        original: &Url,
        tracker_url: Url,
    ) -> anyhow::Result<()> {
        trace!(url=%tracker_url, "starting monitor");
        let mut event = Some(tracker_comms_http::TrackerRequestEvent::Started);

        let backoff = ExponentialBuilder::new()
            .without_max_times()
            .with_jitter()
            .with_factor(2.)
            .with_min_delay(Duration::from_secs(10))
            .with_max_delay(Duration::from_secs(600));
        let mut delays = backoff.build();
        let mut first = true;
        loop {
            let wait = self.retries.remaining(original, Some(self.info_hash));
            if !wait.is_zero() {
                if first {
                    self.stats
                        .report(original, TrackerState::Failed(TrackerFailure::Rejected));
                }
                if wait == Duration::MAX {
                    return Ok(());
                }
                first = false;
                tokio::time::sleep(wait.min(Duration::from_secs(86400))).await;
                continue;
            }
            first = false;
            let interval = match self
                .tracker_one_request_http(original, &tracker_url, event)
                .await
            {
                Ok(interval) => interval,
                Err(err) => {
                    let failure = if let Some(e) = err.downcast_ref::<reqwest::Error>() {
                        if e.is_timeout() {
                            TrackerFailure::Timeout
                        } else if let Some(status) = e.status() {
                            TrackerFailure::Http(status.as_u16())
                        } else if e.is_connect() {
                            TrackerFailure::Connect
                        } else {
                            TrackerFailure::InvalidResponse
                        }
                    } else if let Some(reason) = err.downcast_ref::<AnnounceError>() {
                        reason.0
                    } else {
                        TrackerFailure::InvalidResponse
                    };

                    self.stats.report(original, TrackerState::Failed(failure));
                    if self
                        .retries
                        .remaining(original, Some(self.info_hash))
                        .is_zero()
                    {
                        tokio::time::sleep(delays.next().expect("unlimited backoff")).await;
                    }
                    continue;
                }
            };
            delays = backoff.build();
            event = None;
            let interval = self.force_tracker_interval.unwrap_or(interval);
            debug!("sleeping for {:?} after calling tracker", interval);
            tokio::time::sleep(interval).await;
        }
    }

    async fn tracker_one_request_http(
        &self,
        original: &Url,
        tracker_url: &Url,
        event: Option<tracker_comms_http::TrackerRequestEvent>,
    ) -> anyhow::Result<Duration> {
        let _permit = if self.stats.get().is_completed() {
            Some(self.http.seed_requests.acquire().await?)
        } else {
            None
        };
        if let (Some([v4, v6]), Some(_)) = (&self.http.families, tracker_url.domain()) {
            let (a, b) = tokio::join!(
                self.announce_http(v4, original, tracker_url, event),
                self.announce_http(v6, original, tracker_url, event)
            );
            return match (a, b) {
                (Ok(a), Ok(b)) => Ok(a.max(b)),
                (Ok(wait), _) | (_, Ok(wait)) => Ok(wait),
                (Err(a), Err(b)) => Err(
                    if a.downcast_ref::<reqwest::Error>()
                        .is_some_and(|e| e.is_connect())
                    {
                        b
                    } else {
                        a
                    },
                ),
            };
        }
        self.announce_http(&self.http.default, original, tracker_url, event)
            .await
    }

    async fn announce_http(
        &self,
        client: &reqwest::Client,
        original: &Url,
        tracker_url: &Url,
        event: Option<tracker_comms_http::TrackerRequestEvent>,
    ) -> anyhow::Result<Duration> {
        let stats = self.stats.get();
        let request = tracker_comms_http::TrackerRequest {
            info_hash: &self.info_hash,
            peer_id: &self.peer_id,
            port: self.announce_port,
            uploaded: stats.uploaded_bytes,
            downloaded: stats.downloaded_bytes,
            left: stats.get_left_to_download_bytes(),
            compact: true,
            no_peer_id: false,
            event: if stats.partial_seed {
                Some(tracker_comms_http::TrackerRequestEvent::Paused)
            } else {
                event
            },
            ip: None,
            numwant: None,
            key: Some(self.key),
            trackerid: None,
        };

        let mut url = tracker_url.clone();

        let mut queries = request.as_querystring();
        if let Some(url_query) = url.query() {
            queries.push('&');
            queries.push_str(url_query);
        }
        url.set_query(Some(&queries));

        let response = client
            .get(url)
            .timeout(Duration::from_secs(20))
            .send()
            .await?;
        let status = response.status();
        let status_error = response.error_for_status_ref().err();
        let bytes = super::policy::response_body(response, 2 << 20).await?;
        self.retries
            .remember(original, Some(self.info_hash), &bytes);
        if let Some(err) = status_error {
            return Err(err.into());
        }
        if !status.is_success() {
            bail!("tracker responded with {status}");
        }
        let prefix = bytes.trim_ascii_start();
        if prefix
            .get(..5)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"<html"))
            || prefix
                .get(..14)
                .is_some_and(|p| p.eq_ignore_ascii_case(b"<!doctype html"))
        {
            return Err(AnnounceError(TrackerFailure::Html).into());
        }
        if let Ok((error, _)) =
            bencode::from_bytes_with_rest::<tracker_comms_http::TrackerError>(&bytes)
        {
            let _ = error.failure_reason;
            return Err(AnnounceError(TrackerFailure::Rejected).into());
        };
        let response = bencode::from_bytes_with_rest::<tracker_comms_http::TrackerResponse>(&bytes)
            .map_err(|e| {
                tracing::trace!("error deserializing TrackerResponse: {e:#}");
                e.into_kind()
            })?
            .0;

        if let Some(ip) = super::policy::external_ip(&bytes) {
            self.stats.external_ip(ip);
        }
        self.stats.report(original, TrackerState::Success);
        for peer in response.iter_peers() {
            self.tx.send(peer).await?;
        }
        Ok(Duration::from_secs(
            response.min_interval.unwrap_or(response.interval),
        ))
    }

    async fn task_single_tracker_monitor_udp(
        &self,
        original: &Url,
        url: Url,
        client: UdpTrackerClient,
    ) -> anyhow::Result<()> {
        if url.scheme() != "udp" {
            bail!("expected UDP scheme in {}", url);
        }
        let (host, port) = (
            url.host().context("missing host")?,
            url.port().context("missing port")?,
        );

        let mut sleep_interval: Option<Duration> = None;
        let mut prev_addrs: Option<UdpTrackerResolveResult> = None;
        loop {
            if let Some(i) = sleep_interval {
                trace!(interval=?sleep_interval, "sleeping");
                tokio::time::sleep(i).await;
            }

            // This should retry forever until the addrs are resolved.
            let addrs = (async || {
                udp_tracker_to_socket_addrs(&client, host.clone(), port, self.public_only)
                    .instrument(trace_span!("resolve", ?host))
                    .await
                    .or_else(|err| prev_addrs.ok_or(err))
            })
            .retry(
                ExponentialBuilder::new()
                    .without_max_times()
                    .with_max_delay(Duration::from_secs(60))
                    .with_jitter(),
            )
            .notify(|err, retry| {
                self.stats
                    .report(original, TrackerState::Failed(TrackerFailure::Resolve));
                debug!(retry_in=?retry, "error resolving tracker: {err:#}")
            })
            .await
            .context("this shouldn't happen: failed resolving tracker addrs")?;

            prev_addrs = Some(addrs);

            match addrs {
                UdpTrackerResolveResult::One(addr) => {
                    match self
                        .tracker_one_request_udp(addr, &client, &url)
                        .instrument(trace_span!("udp request", ?addr))
                        .await
                    {
                        Ok(sleep) => {
                            self.stats.report(original, TrackerState::Success);
                            sleep_interval = Some(sleep)
                        }
                        Err(_) => {
                            self.stats
                                .report(original, TrackerState::Failed(TrackerFailure::Udp));
                            sleep_interval = Some(sleep_interval.unwrap_or(Duration::from_secs(60)))
                        }
                    }
                }
                UdpTrackerResolveResult::Two(v4, v6) => {
                    let (r4, r6) = tokio::join!(
                        self.tracker_one_request_udp(v4.into(), &client, &url)
                            .instrument(trace_span!("udp request", addr=?v4)),
                        self.tracker_one_request_udp(v6.into(), &client, &url)
                            .instrument(trace_span!("udp request", addr=?v6))
                    );
                    self.stats.report(
                        original,
                        if r4.is_ok() || r6.is_ok() {
                            TrackerState::Success
                        } else {
                            TrackerState::Failed(TrackerFailure::Udp)
                        },
                    );
                    sleep_interval = Some(
                        r4.into_iter()
                            .chain(r6)
                            .max()
                            .or(sleep_interval)
                            .unwrap_or(Duration::from_secs(60)),
                    )
                }
            }
        }
    }

    async fn tracker_one_request_udp(
        &self,
        addr: SocketAddr,
        client: &UdpTrackerClient,
        url: &Url,
    ) -> anyhow::Result<Duration> {
        use tracker_comms_udp::*;

        let stats = self.stats.get();
        let _permit = if stats.is_completed() {
            Some(self.http.seed_requests.acquire().await?)
        } else {
            None
        };
        let request = AnnounceFields {
            url_data: url[url::Position::BeforePath..url::Position::AfterQuery].to_owned(),
            info_hash: self.info_hash,
            peer_id: self.peer_id,
            downloaded: stats.downloaded_bytes,
            left: stats.get_left_to_download_bytes(),
            uploaded: stats.uploaded_bytes,
            event: match stats.torrent_state {
                TrackerCommsStatsState::None => EVENT_NONE,
                TrackerCommsStatsState::Live if stats.partial_seed => EVENT_NONE,
                TrackerCommsStatsState::Live => {
                    if stats.is_completed() {
                        EVENT_COMPLETED
                    } else {
                        EVENT_STARTED
                    }
                }
            },
            key: self.key,
            port: self.announce_port,
        };

        match client.announce(addr, request).await {
            Ok(response) => {
                trace!(len = response.addrs.len(), "received announce response");
                for addr in response.addrs {
                    self.tx.send(addr).await.context("rx closed")?;
                }
                let sleep = response.interval.max(5);
                let sleep = Duration::from_secs(sleep as u64);
                Ok(sleep)
            }
            Err(e) => {
                debug!(?addr, "error reading announce response: {e:#}");
                Err(e)
            }
        }
    }
}

#[tokio::test]
async fn drains_more_than_one_channel_of_peers_and_drops_monitors() -> anyhow::Result<()> {
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio_util::sync::CancellationToken;

    struct Stats {
        _guard: Arc<std::sync::OnceLock<std::net::IpAddr>>,
    }
    impl TorrentStatsProvider for Stats {
        fn report(&self, url: &Url, state: TrackerState) {
            assert_eq!(url.as_str(), "udp://tracker.example.com:1/announce");
            assert!(matches!(state, TrackerState::Success));
        }
        fn external_ip(&self, ip: std::net::IpAddr) {
            self._guard.set(ip).unwrap();
        }
        fn get(&self) -> TrackerCommsStats {
            TrackerCommsStats {
                partial_seed: true,
                total_bytes: 10,
                downloaded_bytes: 4,
                ..Default::default()
            }
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = Url::parse("udp://tracker.example.com:1/announce")?;
    let addr = listener.local_addr()?;
    let dns = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
    let resolver = {
        use hickory_resolver::{
            TokioResolver,
            config::{NameServerConfigGroup, ResolverConfig},
        };
        let names =
            NameServerConfigGroup::from_ips_clear(&[addr.ip()], dns.local_addr()?.port(), true);
        let config = ResolverConfig::from_parts(None, vec![], names);
        TokioResolver::builder_with_config(config, Default::default()).build()
    };
    let reply = async {
        use hickory_resolver::proto::{
            op::{Message, MessageType},
            rr::{RData, Record, rdata::TXT},
        };
        let mut buf = [0; 1024];
        let (len, from) = dns.recv_from(&mut buf).await?;
        let mut answer = Message::from_vec(&buf[..len])?;
        let name = answer.queries()[0].name().clone();
        assert_eq!(
            name.to_string().to_ascii_lowercase(),
            "tracker.example.com."
        );
        let txt = TXT::new(vec!["BITTOR".into(), format!("RENT TCP:{}", addr.port())]);
        answer
            .set_message_type(MessageType::Response)
            .set_recursion_available(true)
            .add_answer(Record::from_rdata(name, 60, RData::TXT(txt)));
        dns.send_to(&answer.to_vec()?, from).await?;
        Ok::<_, anyhow::Error>(())
    };
    let serve = async {
        let (mut socket, _) = listener.accept().await?;
        let mut lines = BufReader::new(&mut socket).lines();
        let request = lines.next_line().await?.unwrap();
        assert!(request.contains("&event=paused&") && request.contains("&left=6&"));
        while lines
            .next_line()
            .await?
            .is_some_and(|line| !line.is_empty())
        {}
        let mut body = b"d11:external ip4:\x08\x08\x04\x048:intervali1800e5:peers192:".to_vec();
        for n in 1..=32 {
            body.extend_from_slice(&[127, 0, 0, 1, 1, n]);
        }
        body.push(b'e');
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(headers.as_bytes()).await?;
        socket.write_all(&body).await
    };

    let cancel = CancellationToken::new();
    let udp = UdpTrackerClient::new(cancel.clone(), [127, 0, 0, 1].into()).await?;
    let guard = Arc::new(std::sync::OnceLock::new());
    let mut peers = TrackerComms::start(
        Id20::new([1; 20]),
        Id20::new([2; 20]),
        HashSet::from([url]),
        Box::new(Stats {
            _guard: guard.clone(),
        }),
        None,
        6881,
        TrackerHttp {
            seed_requests: std::sync::Arc::new(tokio::sync::Semaphore::new(16)),
            preferences: Some(Arc::new(resolver)),
            default: reqwest::Client::builder()
                .no_proxy()
                .resolve("tracker.example.com", SocketAddr::new(addr.ip(), 0))
                .build()?,
            families: None,
        },
        udp,
        false,
        Default::default(),
    )
    .unwrap();
    let receive = async {
        for n in 1..=32 {
            assert_eq!(
                peers.next().await,
                Some(SocketAddr::from(([127, 0, 0, 1], 256 + n)))
            );
        }
    };
    let (dns_result, result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(reply, serve, receive)
    })
    .await?;
    dns_result?;
    result?;
    assert_eq!(guard.get().copied(), Some([8, 8, 4, 4].into()));
    assert_eq!(Arc::strong_count(&guard), 2);
    drop(peers);
    assert_eq!(Arc::strong_count(&guard), 1);
    cancel.cancel();
    Ok(())
}

#[tokio::test]
async fn dual_http_announce_uses_shared_key_and_accepts_peers6_only() -> anyhow::Result<()> {
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    async fn serve(listener: TcpListener, body: &[u8]) -> anyhow::Result<()> {
        let (mut socket, _) = listener.accept().await?;
        let mut lines = BufReader::new(&mut socket).lines();
        let request = lines.next_line().await?.unwrap();
        assert!(request.contains("&key=12345"));
        while lines.next_line().await?.is_some_and(|s| !s.is_empty()) {}
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .as_bytes(),
            )
            .await?;
        socket.write_all(body).await?;
        Ok(())
    }

    let v4 = TcpListener::bind("127.0.0.1:0").await?;
    let v6 = TcpListener::bind("[::1]:0").await?;
    let client = |addr| {
        reqwest::Client::builder()
            .no_proxy()
            .resolve("tracker.test", addr)
            .build()
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let comms = TrackerComms {
        http: TrackerHttp {
            seed_requests: std::sync::Arc::new(tokio::sync::Semaphore::new(16)),
            preferences: None,
            default: client(v4.local_addr()?)?,
            families: Some([client(v4.local_addr()?)?, client(v6.local_addr()?)?]),
        },
        announce_port: 6881,
        key: 12345,
        tx,
        info_hash: Id20::new([1; 20]),
        peer_id: Id20::new([2; 20]),
        stats: Box::new(()),
        retries: Default::default(),
        public_only: false,
        force_tracker_interval: None,
    };
    let url = Url::parse("http://tracker.test/announce")?;
    let (a, b, wait) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            serve(v4, b"d8:intervali60e5:peers6:iiiippe"),
            serve(v6, b"d8:intervali90e6:peers618:iiiiiiiiiiiiiiiippe"),
            comms.tracker_one_request_http(&url, &url, None)
        )
    })
    .await?;
    a?;
    b?;
    assert_eq!(wait?, Duration::from_secs(90));
    let peers = [rx.try_recv()?, rx.try_recv()?];
    assert_ne!(peers[0].is_ipv6(), peers[1].is_ipv6());
    Ok(())
}
