//! BEP 17 and BEP 19 mirrors share reservations, verification, storage and download budget
//! with wire peers. Only the top-level url-list changes when adding mirrors.
use super::*;
use crate::meta::{field, item, string};
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use reqwest::{StatusCode, header};
use std::fmt::Write as _;
use tokio::task::JoinSet;
use torrent::{Lease, Traffic};
use url::Url;

const MAX_URLS: usize = 16;
const DEADLINE: Duration = Duration::from_secs(30);

fn mirror(s: &str) -> Result<Url> {
    ensure!(
        s.len() <= 4096 && !s.chars().any(char::is_control),
        "invalid web seed URL"
    );
    let mut url = Url::parse(s).context("invalid web seed URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none(),
        "expected HTTP(S) web seed without credentials"
    );
    url.set_fragment(None);
    Ok(url)
}

#[derive(PartialEq)]
pub(super) enum Seed {
    File(Url),
    Piece(Url),
}

pub fn parse(raw: &[u8]) -> Result<Vec<Seed>> {
    let mut urls = Vec::new();
    for key in [b"url-list".as_slice(), b"httpseeds"] {
        let Some(value) = field(raw, key) else {
            continue;
        };
        let mut push = |mut value: &[u8]| {
            if urls.len() < MAX_URLS
                && let Some(s) = string(&mut value).and_then(|b| std::str::from_utf8(b).ok())
                && let Ok(url) = mirror(s)
            {
                let seed = if key == b"url-list" {
                    Seed::File(url)
                } else {
                    if url
                        .query_pairs()
                        .any(|(k, _)| matches!(k.as_ref(), "info_hash" | "piece" | "ranges"))
                    {
                        return Ok(());
                    }
                    Seed::Piece(url)
                };
                if !urls.contains(&seed) {
                    urls.push(seed);
                }
            }
            Ok(())
        };
        if value.starts_with(b"l") {
            storage::list(value, &mut push)?;
        } else if key == b"url-list" {
            push(value)?;
        }
    }
    Ok(urls)
}

pub fn from_magnet(raw: Vec<u8>, uri: &str) -> Result<Vec<u8>> {
    let urls = Url::parse(uri)?
        .query_pairs()
        .filter(|(k, _)| k == "ws" || k == "as")
        .filter_map(|(_, v)| mirror(&v).ok().map(String::from))
        .take(MAX_URLS)
        .collect();
    merge(raw, urls)
}

pub fn merge(raw: Vec<u8>, add: Vec<String>) -> Result<Vec<u8>> {
    if add.is_empty() {
        return Ok(raw);
    }
    let mut urls = parse(&raw)?;
    for s in add {
        let url = Seed::File(mirror(&s)?);
        if !urls.contains(&url) {
            urls.push(url);
        }
        ensure!(urls.len() <= MAX_URLS, "too many web seeds");
    }
    let mut rest = raw.strip_prefix(b"d").context("invalid metainfo")?;
    let mut out = vec![b'd'];
    let mut pending = true;
    loop {
        let key = if rest == b"e" {
            None
        } else {
            Some(string(&mut rest).context("invalid metainfo key")?)
        };
        if pending && key.is_none_or(|k| k >= b"url-list".as_slice()) {
            out.extend_from_slice(b"8:url-listl");
            for seed in &urls {
                let Seed::File(url) = seed else { continue };
                storage::encode(&mut out, url.as_str().as_bytes());
            }
            out.push(b'e');
            pending = false;
        }
        let Some(key) = key else { break };
        let value = item(&mut rest, 1).context("invalid metainfo value")?;
        if key != b"url-list" {
            storage::encode(&mut out, key);
            out.extend_from_slice(value);
        }
    }
    out.push(b'e');
    ensure!(out.len() <= 64 << 20, "metainfo too large");
    Ok(out)
}

fn file_url(base: &Url, layout: &Layout, file: usize) -> Url {
    let mut url = base.clone();
    if layout.base != layout.folder || base.path().ends_with('/') {
        let path = layout.public_path(file);
        let mut segments = url.path_segments_mut().expect("HTTP base");
        segments.pop_if_empty();
        for part in path.iter() {
            segments.push(part.to_str().expect("validated file name"));
        }
    }
    url
}

fn piece_url(base: &Url, layout: &Layout, i: usize) -> Url {
    let mut url = base.clone();
    let mut query = base.query().unwrap_or_default().to_owned();
    if !query.is_empty() {
        query.push('&');
    }
    write!(
        query,
        "info_hash={}&piece={i}",
        percent_encode(&layout.hash.0, NON_ALPHANUMERIC)
    )
    .unwrap();
    if layout.len(i) < layout.wire_len(i) {
        write!(query, "&ranges=0-{}", layout.len(i) - 1).unwrap();
    }
    url.set_query(Some(&query));
    url
}

async fn retry_delay(mut response: reqwest::Response) -> Result<Duration> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(body.len() + chunk.len() <= 32, "invalid HTTP seed delay");
        body.extend_from_slice(&chunk);
    }
    let text = std::str::from_utf8(&body)?.trim_ascii();
    ensure!(
        text.bytes().all(|b| b.is_ascii_digit()),
        "invalid HTTP seed delay"
    );
    Ok(Duration::from_secs(text.parse::<u32>()?.max(1).into()))
}

pub(super) struct Client {
    pieces: reqwest::Client,
    http: reqwest::Client,
    slots: Semaphore,
}

impl Client {
    pub fn new() -> Result<Self> {
        let build = |policy| {
            reqwest::Client::builder()
                .user_agent("Z-Torrent/0.1")
                .connect_timeout(Duration::from_secs(8))
                .redirect(policy)
                .build()
        };
        Ok(Self {
            http: build(reqwest::redirect::Policy::limited(5))?,
            pieces: build(reqwest::redirect::Policy::none())?,
            slots: Semaphore::new(8),
        })
    }

    pub fn start(&self, tasks: &mut JoinSet<()>, n: &Arc<Native>, t: Arc<Torrent>) {
        let slots = Arc::new(Semaphore::new(2));
        for index in 0..t.store.layout.web_seeds.len() {
            let (n, t, slots) = (n.clone(), t.clone(), slots.clone());
            tasks.spawn(async move {
                let client = n.web.as_ref().unwrap();
                client.run(&n, &t, index, &slots).await;
            });
        }
    }

    async fn run(&self, n: &Native, t: &Arc<Torrent>, index: usize, slots: &Semaphore) {
        let addr = network::Endpoint::Web(index);
        let traffic = Arc::new(Traffic {
            transport: "webseed",
            ..Default::default()
        });
        let mut backoff = 1;
        loop {
            let work = t.work.notified();
            let local = slots.acquire().await.unwrap();
            let global = self.slots.acquire().await.unwrap();
            let Ok(slot) = n.peer_slots.try_acquire() else {
                drop((global, local));
                tokio::time::sleep(Duration::from_millis(250)).await;
                continue;
            };
            let mut retry = None;
            let lease = {
                let mut p = t.progress.lock();
                if p.peers.len() >= p.budget.grant || p.peers.contains_key(&addr) {
                    None
                } else if let Some(lease) = t.reserve_from(&mut p, addr, None, |_| true, &mut retry)
                {
                    p.peers.insert(addr, traffic.clone());
                    Some(lease)
                } else {
                    None
                }
            };
            let Some(lease) = lease else {
                drop((global, local, slot));
                if let Some(retry) = retry {
                    tokio::select! { _=retry.wait(&t.memory)=>(), _=work=>() }
                } else {
                    work.await;
                }
                continue;
            };
            let guard = peer::Connection {
                torrent: t.clone(),
                addr,
            };
            let piece = lease.i;
            let result = tokio::select! {
                result = self.download(n, t, index, lease, &traffic) => result,
                result = t.wait(&t.piece_ready, |p| p.verified[piece]) => result.map(|_|None),
            };
            drop((guard, global, local, slot));
            if let Ok(Some(delay)) = result {
                tokio::time::sleep(delay).await;
            } else if result.is_err() {
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(60);
            } else {
                backoff = 1;
            }
        }
    }

    async fn download(
        &self,
        n: &Native,
        t: &Torrent,
        index: usize,
        mut lease: Lease,
        traffic: &Traffic,
    ) -> Result<Option<Duration>> {
        let layout = &t.store.layout;
        let size = layout.len(lease.i);
        let mut data = lease.buffer.take().unwrap();
        if !layout.padding.is_empty() {
            data.fill(0);
        }
        match &layout.web_seeds[index] {
            Seed::Piece(base) => {
                let request = self
                    .pieces
                    .get(piece_url(base, layout, lease.i))
                    .header(header::ACCEPT_ENCODING, "identity");
                let response = timeout(DEADLINE, request.send()).await??;
                match response.status() {
                    StatusCode::OK => {
                        Self::receive(n, t, traffic, &mut lease, response, &mut data).await?
                    }
                    StatusCode::SERVICE_UNAVAILABLE => {
                        return Ok(Some(timeout(DEADLINE, retry_delay(response)).await??));
                    }
                    _ => bail!("unexpected HTTP seed status"),
                }
            }
            Seed::File(base) => {
                let mut ranges = Vec::new();
                layout.ranges(lease.i * layout.piece, size, |file, offset, range| {
                    ranges.push((file, offset as usize, range));
                    Ok(())
                })?;
                for (file, start, range) in ranges {
                    let len = range.len();
                    let end = start + len - 1;
                    let total = layout.files[file].length;
                    let url = file_url(base, layout, file);
                    let request = self
                        .http
                        .get(url)
                        .header(header::RANGE, format!("bytes={start}-{end}"))
                        .header(header::ACCEPT_ENCODING, "identity");
                    let response = timeout(DEADLINE, request.send()).await??;
                    match response.status() {
                        StatusCode::PARTIAL_CONTENT => {
                            let expected = format!("bytes {start}-{end}/{total}");
                            ensure!(
                                response
                                    .headers()
                                    .get(header::CONTENT_RANGE)
                                    .is_some_and(|v| v == expected.as_str()),
                                "incorrect web seed range"
                            );
                        }
                        StatusCode::OK if start == 0 && len == total => (),
                        _ => bail!("unexpected web seed status"),
                    }
                    Self::receive(n, t, traffic, &mut lease, response, &mut data[range]).await?;
                }
            }
        }
        tokio::task::spawn_blocking(move || lease.commit(&data)).await??;
        Ok(None)
    }

    async fn receive(
        n: &Native,
        t: &Torrent,
        traffic: &Traffic,
        lease: &mut Lease,
        mut response: reqwest::Response,
        data: &mut [u8],
    ) -> Result<()> {
        let len = data.len();
        let mut cursor = 0;
        ensure!(
            response.content_length().is_none_or(|n| n == len as u64),
            "incorrect web seed length"
        );
        let mut left = len;
        while let Some(chunk) = timeout(DEADLINE, response.chunk()).await?? {
            ensure!(chunk.len() <= left, "oversized web seed body");
            for part in chunk.chunks(BLOCK) {
                n.down.charge(part.len()).await;
                t.received.fetch_add(part.len() as u64, Ordering::Relaxed);
                t.meter.record(part.len(), 0);
                t.events.traffic();
                traffic.down.fetch_add(part.len() as u64, Ordering::Relaxed);
                data[cursor..cursor + part.len()].copy_from_slice(part);
                cursor += part.len();
            }
            lease.progressed(Instant::now());
            left -= chunk.len();
        }
        ensure!(left == 0, "truncated web seed body");
        Ok(())
    }
}
