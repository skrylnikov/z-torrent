use super::*;
use crate::meta::{field, int};
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use url::Url;

/// Exact counters reported by an HTTP tracker for a single swarm (BEP 48).
#[derive(Debug, serde::Serialize)]
pub struct TrackerScrape {
    pub complete: usize,
    pub incomplete: usize,
    pub downloaded: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloaders: Option<usize>,
}

fn scrape_url(mut url: Url, hashes: &[Id20]) -> Result<Url> {
    ensure!(
        matches!(url.scheme(), "http" | "https"),
        "expected an HTTP(S) tracker"
    );
    ensure!(
        (1..=64).contains(&hashes.len()),
        "expected 1 to 64 info hashes"
    );
    let (base, last) = url
        .path()
        .rsplit_once('/')
        .context("missing announce path")?;
    let suffix = last
        .strip_prefix("announce")
        .context("tracker does not support scrape")?;
    url.set_path(&format!("{base}/scrape{suffix}"));
    url.set_fragment(None);
    ensure!(
        !url.query_pairs().any(|(key, _)| key == "info_hash"),
        "unexpected info_hash in tracker URL"
    );
    let mut query = url.query().unwrap_or_default().to_owned();
    for hash in hashes {
        if !query.is_empty() {
            query.push('&')
        }
        query.push_str("info_hash=");
        query.extend(percent_encode(&hash.0, NON_ALPHANUMERIC));
    }
    url.set_query(Some(&query));
    Ok(url)
}

fn parse(body: &[u8], hashes: &[Id20]) -> Result<HashMap<String, TrackerScrape>> {
    ensure!(
        field(body, b"failure reason").is_none() && field(body, b"failure_reason").is_none(),
        "tracker rejected scrape"
    );
    let files = field(body, b"files").context("missing scrape files")?;
    let mut result = HashMap::new();
    for hash in hashes {
        let Some(row) = field(files, &hash.0) else {
            continue;
        };
        result.insert(
            hash.as_string(),
            TrackerScrape {
                complete: int(row, b"complete").context("missing complete")?,
                incomplete: int(row, b"incomplete").context("missing incomplete")?,
                downloaded: int(row, b"downloaded").context("missing downloaded")?,
                downloaders: int(row, b"downloaders"),
            },
        );
    }
    ensure!(!result.is_empty(), "no requested hashes in scrape response");
    Ok(result)
}

impl Native {
    pub(super) async fn tracker_scrape(
        &self,
        announce: &str,
        hashes: &[Id20],
    ) -> Result<HashMap<String, TrackerScrape>> {
        self.ensure_open()?;
        let (http, _) = self.trackers.as_ref().context("trackers disabled")?;
        let announce = Url::parse(announce)?;
        let mut url = scrape_url(announce.clone(), hashes)?;
        ensure!(self.ip_tracker(&url), "tracker rejected by address policy");
        let request = async {
            if let Some(resolver) = &http.preferences
                && hashes
                    .iter()
                    .all(|hash| self.check_public_hash(*hash).is_ok())
            {
                let endpoint = announce::preferences::endpoint(Some(resolver), &announce, false)
                    .await
                    .context("no HTTP tracker permitted by BEP 34")?;
                url.set_port(endpoint.port())
                    .map_err(|_| anyhow::anyhow!("invalid tracker port"))?;
            }
            ensure!(
                self.tracker_retries.remaining(&url, None).is_zero(),
                "scrape blocked by tracker retry policy"
            );
            let response = http
                .default
                .get(url.clone())
                .timeout(Duration::from_secs(10))
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            let status = response.status();
            let body = announce::response_body(response, 256 * 1024).await?;
            self.tracker_retries.remember(&url, None, &body);
            ensure!(status.is_success(), "scrape HTTP {status}");
            parse(&body, hashes)
        };
        tokio::select! {
            _=self.cancel.cancelled()=>bail!("session closed"),
            result=request=>result,
        }
    }

    pub(super) fn check_public_hash(&self, hash: Id20) -> Result<()> {
        ensure!(
            !self.torrents.lock().values().any(|t| {
                let l = &t.store.layout;
                l.private && (l.hash == hash || l.other_swarm() == Some(hash))
            }),
            "private torrents only accept tracker peers"
        );
        Ok(())
    }

    pub(super) async fn dht_scrape(&self, hash: Id20) -> Result<Option<z_torrent_dht::DhtScrape>> {
        self.ensure_open()?;
        self.check_public_hash(hash)?;
        let dht = self.dht.first().context("DHT disabled")?;
        Ok(dht.scrape(hash).await)
    }
}

#[test]
fn http_scrape_preserves_passkey_and_binary_hashes() -> Result<()> {
    let hashes = [Id20::new([0xff; 20]), Id20::new([0; 20])];
    let url = scrape_url(
        "https://example.org/a/announce.php?k=x%2By".parse()?,
        &hashes,
    )?;
    assert_eq!(url.path(), "/a/scrape.php");
    assert_eq!(
        url.query().unwrap(),
        format!(
            "k=x%2By&info_hash={}&info_hash={}",
            "%FF".repeat(20),
            "%00".repeat(20)
        )
    );
    assert!(scrape_url("https://example.org/other?x=announce".parse()?, &hashes).is_err());
    let mut raw = b"d5:filesd".to_vec();
    for hash in hashes {
        raw.extend(b"20:");
        raw.extend(hash.0);
        raw.extend(b"d8:completei2e10:downloadedi4e10:incompletei3ee");
    }
    raw.extend(b"ee");
    assert_eq!(parse(&raw, &hashes)?.len(), 2);
    assert!(parse(b"d14:failure reason6:deniede", &hashes).is_err());
    Ok(())
}
