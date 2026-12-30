use super::ffi::Callbacks;
use serde::Deserialize;
use std::{net::SocketAddr, num::NonZeroU32, path::PathBuf};

#[derive(Default, Deserialize, serde::Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Encryption {
    #[default]
    Off,
    Preferred,
    Required,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    #[serde(rename = "engine")]
    pub(super) _engine: Option<Engine>,
    pub(super) root: PathBuf,
    #[serde(skip)]
    pub(super) download_roots: Vec<PathBuf>,
    pub(super) state_dir: Option<PathBuf>,
    pub(super) listen: Option<SocketAddr>,
    pub(super) announce_port: Option<u16>,
    pub(super) ipv4_only: Option<bool>,
    pub(super) tcp: Option<bool>,
    pub(super) ut_pex: Option<bool>,
    pub(super) tcp_encryption: Option<Encryption>,
    pub(super) utp: Option<bool>,
    #[serde(default)]
    pub(super) utp_fast_start: bool,
    #[serde(default)]
    pub(super) utp_hybrid: bool,
    pub(super) webrtc: Option<bool>,
    #[cfg(feature = "webrtc")]
    pub(super) rtc_port_range: Option<[u16; 2]>,
    #[cfg(feature = "webrtc")]
    #[serde(default)]
    pub(super) rtc_relay_only: bool,
    #[cfg(feature = "webrtc")]
    pub(super) rtc_host: Option<std::net::Ipv4Addr>,
    #[cfg(feature = "webrtc")]
    #[serde(default)]
    pub(super) rtc_adaptive: bool,
    pub(super) web_seeds: Option<bool>,
    pub(super) http_listen: Option<SocketAddr>,
    pub(super) http_origin: Option<String>,
    pub(super) ice_servers: Option<Vec<String>>,
    pub(super) dht: Option<bool>,
    #[serde(default)]
    pub(super) dht_read_only: bool,
    #[serde(default)]
    pub(super) dht_bind: Vec<std::net::IpAddr>,
    #[cfg(feature = "sqlite")]
    #[serde(skip)]
    pub(super) catalog_mib: u32,
    pub(super) dht_port: Option<u16>,
    pub(super) bootstrap: Option<Vec<String>>,
    #[serde(default)]
    pub(super) public_trackers_only: bool,
    pub(super) trackers: Option<bool>,
    #[serde(default)]
    pub(super) tracker_dns_preferences: bool,
    pub(super) local_discovery: Option<bool>,
    pub(super) upnp: Option<bool>,
    pub(super) fast_resume: Option<bool>,
    pub(super) rebuffer_ms: Option<u32>,
    pub(super) playback_bps: Option<NonZeroU32>,
    pub(super) read_ahead_bytes: Option<usize>,
    pub(super) ram_bytes: Option<usize>,
    #[serde(skip)]
    pub(super) custom_store: Option<Callbacks>,
    pub(super) buffer_bytes: Option<usize>,
    pub(super) cache_bytes: Option<usize>,
    pub(super) nat_pmp: Option<bool>,
    pub(super) nat_pmp_gateway: Option<std::net::SocketAddrV4>,
    pub(super) session_peer_limit: Option<usize>,
    pub(super) peer_limit: Option<usize>,
    #[serde(default)]
    pub(super) read_only_seeds: bool,
    #[serde(default)]
    pub(super) download_only: bool,
    #[serde(default)]
    pub(super) super_seed: bool,
    #[cfg(feature = "webrtc")]
    #[serde(default)]
    pub(super) low_latency: bool,
    pub(super) upload_slots: Option<usize>,
    pub(super) download_slots: Option<usize>,
    pub(super) workers: Option<usize>,
    pub(super) download_bps: Option<NonZeroU32>,
    pub(super) upload_bps: Option<NonZeroU32>,
}

#[derive(Deserialize, serde::Serialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Strategy {
    #[default]
    Sequential,
    Rarest,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Engine {
    Native,
}
