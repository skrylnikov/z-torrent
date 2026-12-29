//! BEP 24 observations and BEP 31 query-specific delays survive tracker rotation.
use super::super::*;
use crate::meta::{blob, int};
use std::net::IpAddr;
use url::Url;

pub(in super::super) async fn response_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        ensure!(
            body.len() + chunk.len() <= limit,
            "tracker response too large"
        );
        body.extend(chunk);
    }
    Ok(body)
}

pub(super) fn external_ip(body: &[u8]) -> Option<IpAddr> {
    let raw = blob(body, b"external ip")?;
    let ip = match raw.len() {
        4 => IpAddr::from(<[u8; 4]>::try_from(raw).ok()?),
        16 => IpAddr::from(<[u8; 16]>::try_from(raw).ok()?).to_canonical(),
        _ => return None,
    };
    ports::external(ip).then_some(ip)
}

fn delay(body: &[u8]) -> Option<Duration> {
    blob(body, b"failure reason").or_else(|| blob(body, b"failure_reason"))?;
    let minutes = match blob(body, b"retry in") {
        Some(b"never") => return Some(Duration::MAX),
        Some(s) if s.iter().all(u8::is_ascii_digit) => {
            std::str::from_utf8(s).ok()?.parse::<u64>().ok()?
        }
        _ => int(body, b"retry in")? as u64,
    };
    (minutes > 0).then(|| Duration::from_secs(minutes.saturating_mul(60)))
}

#[derive(Default)]
pub(in super::super) struct Retries(Mutex<HashMap<[u8; 20], (Instant, Duration)>>);

impl Retries {
    // Scrape URLs already include the complete set of requested hashes.
    fn key(url: &Url, hash: Option<Id20>) -> [u8; 20] {
        let mut key = Sha1::new();
        if let Some(hash) = hash {
            key.update(hash.0)
        }
        key.update(url.as_str());
        key.finalize().into()
    }
    pub(in super::super) fn remember(&self, url: &Url, hash: Option<Id20>, body: &[u8]) {
        let Some(delay) = delay(body) else { return };
        let mut entries = self.0.lock();
        if entries.len() >= 4096 {
            entries.retain(|_, (start, wait)| start.elapsed() < *wait);
            if entries.len() >= 4096 {
                return;
            }
        }
        entries.insert(Self::key(url, hash), (Instant::now(), delay));
    }
    pub(in super::super) fn remaining(&self, url: &Url, hash: Option<Id20>) -> Duration {
        let entries = self.0.lock();
        if entries.is_empty() {
            return Duration::ZERO;
        }
        match entries.get(&Self::key(url, hash)) {
            None => Duration::ZERO,
            Some((_, Duration::MAX)) => Duration::MAX,
            Some((start, wait)) => wait.saturating_sub(start.elapsed()),
        }
    }
}

#[test]
fn retry_scope_and_units() {
    let cache = Retries::default();
    let url = Url::parse("https://example.org/announce").unwrap();
    let hash = Some(Id20::new([1; 20]));
    let failure = b"d14:failure reason4:busy8:retry ini5ee";
    cache.remember(&url, hash, failure);
    assert!((299..=300).contains(&cache.remaining(&url, hash).as_secs()));
    assert!(cache.remaining(&url, None).is_zero());
    assert!(cache.remaining(&url, Some(Id20::new([2; 20]))).is_zero());
    assert_eq!(
        delay(b"d14:failure reason4:busy8:retry in1:5e"),
        Some(Duration::from_secs(300))
    );
    assert_eq!(
        delay(b"d14:failure reason4:busy8:retry in5:nevere"),
        Some(Duration::MAX)
    );
    for raw in [
        b"d8:retry in5:nevere".as_slice(),
        b"d14:failure reason4:busy8:retry ini0ee",
        b"d14:failure reason4:busy8:retry in3:bade",
    ] {
        assert_eq!(delay(raw), None);
    }
}

#[test]
fn packed_addresses() {
    assert_eq!(
        external_ip(b"d11:external ip4:\x08\x08\x04\x04e"),
        Some([8, 8, 4, 4].into())
    );
    let ip = "2606:4700:4700::1111"
        .parse::<std::net::Ipv6Addr>()
        .unwrap();
    let body = [b"d11:external ip16:".as_slice(), &ip.octets(), b"e"].concat();
    assert_eq!(external_ip(&body), Some(ip.into()));
    assert_eq!(external_ip(b"d11:external ip4:\x7f\0\0\x01e"), None);
    assert_eq!(external_ip(b"d11:external ip7:8.8.8.8e"), None);
}
