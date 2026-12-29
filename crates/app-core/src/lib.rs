macro_rules! tr {
    ($ru:expr, $a:literal, $b:literal $(,)?) => {
        if $ru { $a } else { $b }
    };
}
macro_rules! tf {
    ($ru:expr, $a:literal, $b:literal, $($arg:expr),+ $(,)?) => {
        if $ru {
            format!($a, $($arg),+)
        } else {
            format!($b, $($arg),+)
        }
    };
}
pub mod diagnostics;
pub mod ports;

fn ice_servers(config: Option<&str>) -> Vec<String> {
    config
        .unwrap_or("stun:turn.z-torrent.xyz:3478 stun:stun.cloudflare.com:3478")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// Optional comma-separated local DHT addresses shared by Desktop and Server.
pub fn dht_bind() -> Result<Vec<std::net::IpAddr>, ztorrent_rust::Error> {
    let Some(value) = std::env::var_os("ZT_DHT_BIND") else {
        return Ok(Vec::new());
    };
    let text = value.to_string_lossy();
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|s| {
            s.trim()
                .parse()
                .map_err(|_| ztorrent_rust::Error::msg(format!("Invalid ZT_DHT_BIND address: {s}")))
        })
        .collect()
}

/// Use only the torrent's tracker list. Keep TURN credentials out of saved preferences.
pub fn client_builder(trackers: bool, webrtc: bool) -> ztorrent_rust::ClientBuilder {
    let builder = ztorrent_rust::Client::builder().trackers(trackers);
    if !trackers || !webrtc {
        return builder;
    }
    let servers = std::env::var_os("ZT_ICE_SERVERS");
    builder.webrtc(ice_servers(
        servers.as_ref().map(|s| s.to_str().unwrap_or_default()),
    ))
}

#[test]
fn ice_defaults_can_be_replaced_or_disabled() {
    assert_eq!(
        ice_servers(None),
        [
            "stun:turn.z-torrent.xyz:3478",
            "stun:stun.cloudflare.com:3478"
        ]
    );
    assert!(ice_servers(Some(" ")).is_empty());
    assert_eq!(
        ice_servers(Some("stun:localhost turn:user:pass@localhost")),
        ["stun:localhost", "turn:user:pass@localhost"]
    );
}
