//! BEP 36/39. Only opt-in, publisher-pinned updates may start transfers automatically.
use super::*;
use crate::meta::{blob, field};
use url::Url;

const LIMIT: usize = 2 << 20;

#[derive(Clone, serde::Serialize, Deserialize)]
struct Entry {
    key: String,
    title: String,
    link: String,
}

#[derive(Clone, serde::Serialize, Deserialize)]
pub(super) struct Feed {
    url: String,
    previous: Option<String>,
    #[serde(default)]
    publisher: Option<Vec<u8>>,
    #[serde(default)]
    automatic: bool,
    title: String,
    next: u64,
    entries: Vec<Entry>,
    seen: Vec<String>,
    #[serde(skip)]
    error: Option<String>,
}

impl Entry {
    fn token(&self) -> String {
        key(&format!("{}|{}", self.key, self.link))
    }
}

fn key(data: &str) -> String {
    hex::encode(sha2::Sha256::digest(data.as_bytes()))
}

fn public_url(text: &str) -> Result<Url> {
    ensure!(text.len() <= 2048, "feed URL too long");
    let url = Url::parse(text)?;
    ensure!(url.port() != Some(0), "invalid feed port");
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "expected an HTTP(S) feed URL without credentials or fragment"
    );
    match url.host().context("missing host")? {
        url::Host::Ipv4(ip) => ensure!(ports::external(ip.into()), "non-public address"),
        url::Host::Ipv6(ip) => ensure!(ports::external(ip.into()), "non-public address"),
        url::Host::Domain(_) => (),
    }
    Ok(url)
}

pub(in crate::session::native) fn update_url(raw: &[u8], report: &signing::Report) -> Option<Url> {
    let info = field(raw, b"info")?;
    field(info, b"pieces")?;
    let target = report
        .override_url
        .as_deref()
        .or_else(|| blob(info, b"update-url"))?;
    let url = public_url(std::str::from_utf8(target).ok()?).ok()?;
    (!url.query_pairs().any(|(k, _)| k == "info_hash")).then_some(url)
}

async fn fetch(url: Url) -> Result<Option<Vec<u8>>> {
    let host = url.host_str().context("missing host")?;
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none());
    if let Some(domain) = url.domain() {
        let addrs: Vec<_> = tokio::net::lookup_host((domain, url.port_or_known_default().unwrap()))
            .await?
            .filter(|a| ports::external(a.ip()))
            .take(8)
            .collect();
        ensure!(!addrs.is_empty(), "no public address");
        builder = builder.resolve_to_addrs(host, &addrs);
    }
    let response = builder
        .build()?
        .get(url)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    match response.status().as_u16() {
        200 => Ok(Some(announce::response_body(response, LIMIT).await?)),
        204 | 304 => Ok(None),
        code => bail!("feed HTTP {code}"),
    }
}

fn child<'a>(node: roxmltree::Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|n| n.has_tag_name(tag))?
        .text()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn link(value: &str) -> bool {
    if value.len() > 2048 {
        return false;
    }
    if value.starts_with("magnet:?") {
        return Magnet::parse(value).is_ok_and(|m| m.as_id20().is_some() || m.as_id32().is_some());
    }
    public_url(value).is_ok()
}

impl Feed {
    pub(super) fn due(&self) -> bool {
        self.next <= now() && (self.previous.is_none() || self.entries.is_empty())
    }

    pub(super) fn summary(&self, id: &str, busy: bool) -> Subscription {
        Subscription {
            id: id.into(),
            name: self.title.clone(),
            seq: String::new(),
            hash: self.previous.clone().unwrap_or_default(),
            pending: !self.entries.is_empty(),
            automatic: self.automatic,
            publisher: self.publisher.as_deref().map(signing::fingerprint),
            busy,
            error: self.error.clone(),
            items: Some(
                self.entries
                    .iter()
                    .map(|e| (e.token(), e.title.clone()))
                    .collect(),
            ),
        }
    }

    fn rss(&mut self, raw: &[u8]) -> Result<()> {
        let doc = roxmltree::Document::parse_with_options(
            std::str::from_utf8(raw)?,
            roxmltree::ParsingOptions {
                nodes_limit: 50000,
                ..Default::default()
            },
        )?;
        let root = doc.root_element();
        ensure!(
            root.has_tag_name("rss") && root.attribute("version") == Some("2.0"),
            "expected RSS 2.0"
        );
        let channel = root
            .children()
            .find(|n| n.has_tag_name("channel"))
            .context("missing RSS channel")?;
        self.next = now().saturating_add(
            child(channel, "ttl")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(1200)
                .max(60),
        );
        let host = public_url(&self.url)?.host_str().unwrap().to_owned();
        self.title = format!(
            "RSS · {host} · {}",
            child(channel, "title")
                .unwrap_or("")
                .chars()
                .take(100)
                .collect::<String>()
        );
        let mut unique = HashSet::new();
        self.entries = channel
            .children()
            .filter(|n| n.has_tag_name("item"))
            .filter_map(|item| {
                let url = item
                    .children()
                    .filter(|n| {
                        n.has_tag_name("enclosure")
                            && n.attribute("type") == Some("application/x-bittorrent")
                    })
                    .filter_map(|n| n.attribute("url"))
                    .find(|v| link(v))
                    .or_else(|| {
                        child(item, "link")
                            .filter(|v| {
                                v.starts_with("magnet:?")
                                    || Url::parse(v).is_ok_and(|u| u.path().ends_with(".torrent"))
                            })
                            .filter(|v| link(v))
                    })?;
                let guid = key(child(item, "guid").unwrap_or(url));
                if self.seen.contains(&guid) || !unique.insert(guid.clone()) {
                    return None;
                }
                let title = child(item, "title")
                    .unwrap_or("Torrent")
                    .chars()
                    .take(160)
                    .collect();
                Some(Entry {
                    key: guid,
                    title,
                    link: url.into(),
                })
            })
            .take(50)
            .collect();
        Ok(())
    }

    fn request_url(&self) -> Result<Url> {
        let mut url = public_url(&self.url)?;
        if let Some(hash) = &self.previous {
            ensure!(self.entries.is_empty(), "update already available");
            url.query_pairs_mut().append_pair("info_hash", hash);
        }
        Ok(url)
    }

    async fn refresh(&mut self) -> Result<Option<Vec<u8>>> {
        let Some(raw) = timeout(Duration::from_secs(20), fetch(self.request_url()?)).await?? else {
            return Ok(None);
        };
        self.accept(raw)
    }

    fn verify_update(&self, raw: &[u8]) -> Result<signing::Report> {
        let pin = self
            .publisher
            .as_deref()
            .context("missing publisher certificate")?;
        let report = signing::inspect(raw, Some(pin));
        ensure!(
            report.strong,
            "missing or invalid publisher signature (RSA/SHA-256 required)"
        );
        Ok(report)
    }

    fn accept(&mut self, raw: Vec<u8>) -> Result<Option<Vec<u8>>> {
        if let Some(hash) = &self.previous {
            let l = Layout::parse(&raw, Path::new(""))?;
            if l.hash.as_string() == *hash || self.seen.contains(&l.hash.as_string()) {
                return Ok(None);
            }
            if self.publisher.is_some() || self.automatic {
                self.verify_update(&raw)?;
            }
            if l.private {
                self.automatic = false;
            }
            self.entries.push(Entry {
                key: l.hash.as_string(),
                title: l.name.chars().take(160).collect(),
                link: String::new(),
            });
            return Ok(Some(raw));
        }
        self.rss(&raw)?;
        Ok(None)
    }
}

impl Native {
    pub(super) fn restore_web(&self) -> Result<()> {
        let conn = self.database.as_ref().unwrap().conn.lock();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS web_feeds(id TEXT PRIMARY KEY,record BLOB NOT NULL,pending BLOB)")?;
        let mut stmt = conn.prepare("SELECT id,record FROM web_feeds")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let f: Feed = serde_json::from_slice(&row.get::<_, Vec<u8>>(1)?)?;
            self.subscriptions.lock().web.insert(row.get(0)?, f);
        }
        Ok(())
    }

    fn save_web(&self, id: &str, f: Feed, pending: Option<Vec<u8>>) -> Result<()> {
        let mut subs = self.subscriptions.lock();
        ensure!(
            subs.web.contains_key(id) || subs.web.len() < 16,
            "feed limit reached"
        );
        self.database.as_ref().context("SQLite disabled")?.conn.lock().execute(
            "INSERT INTO web_feeds VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET record=excluded.record,pending=excluded.pending",
            rusqlite::params![id,serde_json::to_vec(&f)?,pending])?;
        subs.web.insert(id.into(), f);
        Ok(())
    }

    pub(in crate::session::native) async fn subscribe_web(
        self: &Arc<Self>,
        text: &str,
        previous: Option<String>,
        publisher: Option<Vec<u8>>,
    ) -> Result<()> {
        let url = public_url(text)?;
        let id = format!(
            "web-{}",
            key(&format!(
                "{}|{}",
                previous.as_deref().unwrap_or_default(),
                url
            ))
        );
        {
            let _guard = self.reserve_subscription(&id)?;
            ensure!(
                !self
                    .subscriptions
                    .lock()
                    .web
                    .iter()
                    .any(|(k, f)| k == &id || (previous.is_some() && f.previous == previous)),
                "already subscribed"
            );
            let title = format!(
                "{} · {}",
                if previous.is_some() { "BEP 39" } else { "RSS" },
                url.host_str().unwrap()
            );
            let mut feed = Feed {
                url: url.into(),
                previous,
                publisher,
                automatic: false,
                title,
                next: now() + 1200,
                entries: vec![],
                seen: vec![],
                error: None,
            };
            if feed.previous.is_none() {
                let raw = timeout(Duration::from_secs(20), fetch(feed.request_url()?))
                    .await??
                    .context("empty RSS response")?;
                feed.rss(&raw)?;
                return self.save_web(&id, feed, None);
            }
            self.save_web(&id, feed, None)?;
        }
        self.web_action(&id, "check").await
    }

    pub(super) async fn web_action(self: &Arc<Self>, id: &str, action: &str) -> Result<()> {
        let _guard = self.reserve_subscription(id)?;
        let db = self.database.as_ref().context("SQLite disabled")?;
        let mut f = self
            .subscriptions
            .lock()
            .web
            .get(id)
            .cloned()
            .context("unknown feed")?;
        if matches!(action, "auto" | "manual") {
            ensure!(
                f.publisher.is_some() && f.previous.is_some(),
                "no verified publisher"
            );
            f.automatic = action == "auto";
            let pending = db.conn.lock().query_row(
                "SELECT pending FROM web_feeds WHERE id=?",
                [id],
                |r| r.get(0),
            )?;
            return self.save_web(id, f, pending);
        }
        let automatic;
        let action = if action == "check" {
            f.next = now() + 1200;
            ensure!(
                f.previous.is_none() || f.entries.is_empty(),
                "update already available"
            );
            let response = f.refresh().await;
            f.error = response.as_ref().err().map(ToString::to_string);
            let pending = response.unwrap_or_default();
            if !f.automatic || pending.is_none() {
                return self.save_web(id, f, pending);
            }
            self.save_web(id, f.clone(), pending)?;
            automatic = format!("take-{}", f.entries[0].token());
            automatic.as_str()
        } else {
            action
        };
        if let Some(token) = action.strip_prefix("take-") {
            let entry = f
                .entries
                .iter()
                .find(|e| e.token() == token)
                .context("feed item changed")?;
            let mut opts = Options {
                base: self.download_dir.lock().clone(),
                ..Default::default()
            };
            let raw = if f.previous.is_some() {
                db.conn
                    .lock()
                    .query_row("SELECT pending FROM web_feeds WHERE id=?", [id], |r| {
                        r.get::<_, Vec<u8>>(0)
                    })?
            } else if entry.link.starts_with("magnet:?") {
                let (raw, peer, files) =
                    timeout(Duration::from_secs(120), self.resolve(&entry.link, &[])).await??;
                opts.peers = peer.into_iter().collect();
                opts.selected = files.map(|v| v.into_iter().collect());
                raw
            } else {
                timeout(Duration::from_secs(20), fetch(public_url(&entry.link)?))
                    .await??
                    .context("missing torrent")?
            };
            let layout = Layout::parse(&raw, Path::new(""))?;
            let hash = layout.hash.as_string();
            ensure!(
                f.previous.is_none() || hash == entry.key,
                "update hash mismatch"
            );
            let report = if f.publisher.is_some() || f.automatic {
                f.verify_update(&raw)?
            } else {
                signing::inspect(&raw, None)
            };
            let next_url = update_url(&raw, &report);
            let raw = if f.automatic {
                ensure!(!layout.private, "private updates require manual approval");
                // BEP 35 does not authenticate trackers, web seeds or peer hints.
                let mut clean = api::Client::magnet_envelope(&raw, &[])?;
                clean.pop();
                clean.extend_from_slice(b"10:signatures");
                clean.extend_from_slice(field(&raw, b"signatures").context("missing signatures")?);
                clean.push(b'e');
                clean
            } else {
                raw
            };
            opts.subfolder = Some(hash.clone());
            self.add(raw, opts, false, false, None).await?;
            if let Some(previous) = f.previous.as_mut() {
                let previous = std::mem::replace(previous, hash);
                let origin = public_url(&f.url)?.origin();
                if let Some(next) = next_url.filter(|url| url.origin() == origin) {
                    f.url = next.into();
                    f.seen.push(previous);
                    f.entries.clear();
                    f.next = now() + 1200;
                } else {
                    return self.remove_web(id);
                }
            } else {
                f.seen.push(entry.key.clone());
                f.entries.retain(|e| !f.seen.contains(&e.key));
            }
            if f.seen.len() > 256 {
                f.seen.remove(0);
            }
            return self.save_web(id, f, None);
        }
        ensure!(action == "unsubscribe", "unsupported feed action");
        self.remove_web(id)
    }

    fn remove_web(&self, id: &str) -> Result<()> {
        self.database
            .as_ref()
            .context("SQLite disabled")?
            .conn
            .lock()
            .execute("DELETE FROM web_feeds WHERE id=?", [id])?;
        self.subscriptions.lock().web.remove(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed() -> Feed {
        Feed {
            url: "https://example.org/rss?series=1".into(),
            previous: None,
            publisher: None,
            automatic: false,
            title: "Example".into(),
            next: 0,
            entries: vec![],
            seen: vec![],
            error: None,
        }
    }

    #[test]
    fn rss_priority_ttl_dedup_and_limits() -> Result<()> {
        for url in [
            "file:///tmp/x",
            "http://127.1/a",
            "http://[::1]/",
            "http://169.254.169.254/",
            "https://user:pass@example.org",
            "http://192.168.1.1",
            "http://[::ffff:127.0.0.1]",
        ] {
            assert!(public_url(url).is_err(), "{url}");
        }
        let mut f = feed();
        let xml=br#"<rss version="2.0"><channel><title>Test</title><ttl>345</ttl>
            <item><guid>first</guid><link>https://example.org/fallback.torrent</link>
                <title>One &amp; two</title>
                <enclosure type="application/x-bittorrent" url="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"/></item>
            <item><guid>first</guid><link>https://example.org/duplicate.torrent</link></item>
            <item><link>http://127.0.0.1/private.torrent</link></item>
            <item><link>https://example.org/next.torrent</link></item>
        </channel></rss>"#;
        let before = now();
        f.rss(xml)?;
        assert!(f.next >= before + 345 && !f.due());
        assert_eq!(f.entries.len(), 2);
        assert!(f.entries[0].link.starts_with("magnet:?"));
        assert_eq!(f.entries[0].title, "One & two");
        f.seen.push(f.entries[0].key.clone());
        f.rss(xml)?;
        assert_eq!(f.entries.len(), 1);
        assert_eq!(f.entries[0].link, "https://example.org/next.torrent");
        assert!(
            f.rss(b"<!DOCTYPE rss [<!ENTITY x 'test'>]><rss version='2.0'><channel/></rss>")
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn update_survives_restart_until_confirmed() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("zt-web-{:032x}", rand::random::<u128>()));
        let root = directory(&dir.join("downloads"))?;
        let state = directory(&dir.join("state"))?;
        let open = || {
            Native::open(
                Config {
                    root: root.clone(),
                    listen: Some(([127, 0, 0, 1], 0).into()),
                    dht: Some(false),
                    fast_resume: Some(true),
                    trackers: Some(false),
                    ..Default::default()
                },
                root.clone(),
                Some(state.clone()),
                true,
            )
        };
        let client = open().await?;
        let mut f = feed();
        let url = &f.url;
        let raw=format!("d4:infod6:lengthi1e4:name1:x12:piece lengthi16384e6:pieces20:1234567890123456789010:update-url{}:{url}ee",url.len()).into_bytes();
        assert_eq!(
            update_url(&raw, &signing::Report::default())
                .unwrap()
                .as_str(),
            url
        );
        let hash = Layout::parse(&raw, Path::new(""))?.hash.as_string();
        f.previous = Some(hash.clone());
        assert!(f.accept(raw.clone())?.is_none());
        f.previous = Some("ab".repeat(20));
        assert_eq!(
            f.request_url()?.query().unwrap(),
            format!("series=1&info_hash={}", "ab".repeat(20))
        );
        assert!(f.accept(b"invalid".to_vec()).is_err());
        let pending = f.accept(raw)?;
        assert!(!f.due() && f.request_url().is_err());
        let action = format!("take-{}", f.entries[0].token());
        client.save_web("web-test", f, pending)?;
        client.stop().await?;
        drop(client);
        let client = open().await?;
        assert!(client.torrents.lock().is_empty());
        assert!(client.web_action("web-test", "auto").await.is_err());
        assert!(client.web_action("web-test", "take-stale").await.is_err());
        client.web_action("web-test", &action).await?;
        assert_eq!(client.torrents.lock().len(), 1);
        {
            let subs = client.subscriptions.lock();
            let next = &subs.web["web-test"];
            assert_eq!(next.previous.as_ref(), Some(&hash));
            assert!(next.entries.is_empty() && !next.due());
            assert!(next.request_url()?.as_str().ends_with(&hash));
        }
        let cleared: bool = client.database.as_ref().unwrap().conn.lock().query_row(
            "SELECT pending IS NULL FROM web_feeds",
            [],
            |row| row.get(0),
        )?;
        assert!(cleared);
        client.web_action("web-test", "unsubscribe").await?;
        assert!(client.subscriptions.lock().web.is_empty());
        assert_eq!(client.torrents.lock().len(), 1);
        let signed = include_bytes!("../bep35.bin");
        let mut pinned = feed();
        pinned.previous = Some(hash);
        pinned.publisher = signing::inspect(signed, None).publisher;
        let mut altered = signed.to_vec();
        let pos = altered.windows(7).position(|s| s == b"/signed").unwrap();
        altered[pos + 1] = b'x';
        assert!(pinned.accept(altered).is_err());
        assert!(pinned.entries.is_empty());
        let pending = pinned.accept(signed.to_vec())?;
        let action = format!("take-{}", pinned.entries[0].token());
        client.save_web("web-signed", pinned, pending)?;
        client.web_action("web-signed", "auto").await?;
        client.stop().await?;
        drop(client);
        let client = open().await?;
        assert!(client.subscriptions.lock().web["web-signed"].automatic);
        client.web_action("web-signed", &action).await?;
        let feeds = client.subscriptions.lock().web.clone();
        let next = &feeds["web-signed"];
        assert_eq!(next.url, "https://example.org/signed");
        {
            let jobs = client.torrents.lock();
            let job = jobs
                .values()
                .find(|job| Some(job.store.layout.hash.as_string()) == next.previous)
                .unwrap();
            assert!(field(&job.raw, b"announce").is_none());
            assert!(next.verify_update(&job.raw)?.strong);
        }
        client.stop().await?;
        drop(client);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
