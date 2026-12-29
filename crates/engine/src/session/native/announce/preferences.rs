//! BEP 34 DNS tracker preferences for direct connections.
use hickory_resolver::TokioResolver;
use std::{sync::Arc, time::Duration};
use tokio::{sync::Semaphore, time::timeout};
use url::Url;

static LOOKUPS: Semaphore = Semaphore::const_new(32);
const TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) fn system() -> Option<Arc<TokioResolver>> {
    let mut builder = TokioResolver::builder_tokio().ok()?;
    builder.options_mut().attempts = 1;
    builder.options_mut().timeout = TIMEOUT;
    builder.options_mut().cache_size = 256;
    Some(Arc::new(builder.build()))
}

pub(crate) async fn endpoint(
    resolver: Option<&TokioResolver>,
    url: &Url,
    allow_udp: bool,
) -> Option<Url> {
    let (Some(resolver), Some(host)) = (resolver, url.domain()) else {
        return Some(url.clone());
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if !host.contains('.')
        || !matches!(url::Host::parse(&host), Ok(url::Host::Domain(_)))
        || matches!(
            host.rsplit('.').next(),
            Some("onion" | "i2p" | "local" | "localhost")
        )
    {
        return Some(url.clone());
    }
    let Ok(_permit) = LOOKUPS.try_acquire() else {
        return Some(url.clone());
    };
    let Ok(Ok(records)) = timeout(TIMEOUT, resolver.txt_lookup(format!("{host}."))).await else {
        return Some(url.clone());
    };
    choose(
        url,
        allow_udp,
        records
            .iter()
            .filter_map(|txt| String::from_utf8(txt.txt_data().concat()).ok()),
    )
}

fn choose(url: &Url, allow_udp: bool, records: impl Iterator<Item = String>) -> Option<Url> {
    let mut declared = false;
    let mut replacement = None;
    let repair = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/" | "/announce");
    for record in records {
        let mut words = record.split(' ');
        if words.next() != Some("BITTORRENT") {
            continue;
        }
        declared = true;
        for word in words {
            let Some((transport, digits)) = word.split_once(':') else {
                continue;
            };
            if digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(port @ 1..) = digits.parse::<u16>() else {
                continue;
            };
            let scheme = match transport {
                "UDP" if allow_udp && url.scheme() != "https" => "udp",
                "TCP" if url.scheme() == "https" => "https",
                "TCP" => "http",
                _ => continue,
            };
            if url.scheme() == scheme && url.port_or_known_default() == Some(port) {
                return Some(url.clone());
            }
            if repair && replacement.is_none() {
                let host = url.domain()?;
                replacement = Url::parse(&format!("{scheme}://{host}:{port}{}", url.path())).ok();
            }
        }
    }
    if declared {
        replacement
    } else {
        Some(url.clone())
    }
}

#[test]
fn respects_preferences_and_preserves_listed_endpoints() {
    let pick = |url: &str, record: &str, udp| {
        choose(
            &Url::parse(url).unwrap(),
            udp,
            [record.to_owned()].into_iter(),
        )
        .map(String::from)
    };
    let url = "http://tracker.example/announce";
    let prefs = "BITTORRENT TCP:65536 UDP:0 TCP:+42 other UDP:1337 TCP:8080";
    assert_eq!(
        pick(url, prefs, true).as_deref(),
        Some("udp://tracker.example:1337/announce")
    );
    assert_eq!(
        pick(url, prefs, false).as_deref(),
        Some("http://tracker.example:8080/announce")
    );
    assert_eq!(
        pick(url, "BITTORRENT UDP:1337 TCP:80", true).as_deref(),
        Some(url)
    );
    assert_eq!(pick(url, "bittorrent UDP:1337", true).as_deref(), Some(url));
    assert_eq!(pick(url, "BITTORRENT DENY ALL", true), None);
    assert_eq!(pick(url, "BITTORRENT", true), None);
    for sensitive in [
        "https://tracker.example/announce",
        "http://tracker.example/abc/announce",
        "http://tracker.example/announce?k=pass",
        "http://user:pass@tracker.example/announce",
    ] {
        assert_eq!(pick(sensitive, "BITTORRENT UDP:1337", true), None);
    }
    assert_eq!(
        pick("https://tracker.example/announce", prefs, true).as_deref(),
        Some("https://tracker.example:8080/announce")
    );
}
