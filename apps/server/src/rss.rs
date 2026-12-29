//! BEP 36 publisher for the local DHT catalog.
use super::*;
use axum::{http::header, response::IntoResponse};
use std::fmt::Write;
use ztorrent_rust::CatalogEntry;

pub(super) async fn feed(State(client): Session, query: String) -> Result<Response, Failure> {
    let Json(view) = torrents::catalog_view(State(client), query).await?;
    Ok((
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        render(&view.entries),
    )
        .into_response())
}

fn render(entries: &[CatalogEntry]) -> String {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel>
<title>Z-Torrent DHT</title>
<link>https://github.com/skrylnikov/z-torrent</link>
<description>Latest entries in the local DHT catalog</description>
<ttl>300</ttl>
"#,
    );
    for entry in entries {
        let hash = &entry.hash;
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        xml.push_str("<item><title>");
        for c in entry.name.chars() {
            match c {
                '&' => xml.push_str("&amp;"),
                '<' => xml.push_str("&lt;"),
                '>' => xml.push_str("&gt;"),
                '\t' | '\n' | '\r' => xml.push(c),
                '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => xml.push('\u{fffd}'),
                _ => xml.push(c),
            }
        }
        // Magnet enclosures have no .torrent file length.
        writeln!(xml, r#"</title><guid isPermaLink="false">{hash}</guid><enclosure type="application/x-bittorrent" url="magnet:?xt=urn:btih:{hash}"/></item>"#).unwrap();
    }
    xml.push_str("</channel></rss>");
    xml
}

#[test]
fn magnet_feed_escapes_titles_and_uses_stable_guids() {
    let hash = "0123456789abcdef0123456789abcdef01234567";
    let mut entry = CatalogEntry {
        name: "Один & два </title>]]>\u{1}\u{ffff}".into(),
        hash: hash.into(),
        size: 456,
        files: 1,
        peers: None,
        seeds: None,
    };
    let xml = render(std::slice::from_ref(&entry));
    assert!(xml.contains("<title>Один &amp; два &lt;/title&gt;]]&gt;��</title>"));
    assert!(xml.contains(&format!(r#"<guid isPermaLink="false">{hash}</guid>"#)));
    assert!(xml.contains(&format!(
        r#"<enclosure type="application/x-bittorrent" url="magnet:?xt=urn:btih:{hash}"/>"#
    )));
    assert!(!xml.contains("length="));
    entry.hash = "\"".repeat(40);
    assert!(!render(&[entry]).contains("<item>"));
}
