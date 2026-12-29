#![doc = include_str!("../README.md")]
mod meta;
mod session;

use meta::Meta;

#[cfg(feature = "webrtc")]
// WebTorrent maps one binary octet to each Unicode code point.
pub(crate) fn binary(raw: &[u8]) -> String {
    raw.iter().map(|&b| char::from(b)).collect()
}

const BLOCK: usize = 16384;
const INVALID: i32 = -1;
const IO: i32 = -2;
type Result<T> = std::result::Result<T, i32>;

unsafe fn bytes<'a>(p: *const u8, n: usize) -> Result<&'a [u8]> {
    if p.is_null() || n > isize::MAX as usize {
        return Err(INVALID);
    }
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}

pub use anyhow::Error;
pub use session::Version;
pub use session::native::api::{
    Activity, AddOptions, Client, ClientBuilder, Connection, DhtItem, DhtSample, DhtScrape,
    DhtSignature, Feed, FeedOptions, FileAttributes, FileInfo, MagnetLookup, Playback, PortMapping,
    QueueEntry, ResolvedMagnet, SampleNode, SeedLimits, Status, Torrent, TorrentInfo,
    TorrentSource, TorrentUpdate, TrackerFailure, TrackerScrape, TrackerState, TransportStats,
    file_byte_range, mutable_target, signing_bytes, update_value,
};
#[cfg(feature = "sqlite")]
pub use session::native::api::{CatalogEntry, CatalogView, Publisher, Subscription};
