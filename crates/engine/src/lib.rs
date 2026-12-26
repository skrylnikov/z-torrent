#![doc = include_str!("../README.md")]
#[cfg(feature = "webrtc")]
mod adaptive;
#[cfg(feature = "webrtc")]
mod io;
mod meta;
#[cfg(feature = "webrtc")]
mod seed;
mod session;
#[cfg(feature = "webrtc")]
mod tracker;
#[cfg(feature = "webrtc")]
mod wire;

use meta::Meta;
#[cfg(feature = "webrtc")]
use std::panic::{AssertUnwindSafe, catch_unwind};

const BLOCK: usize = 16384;
const INVALID: i32 = -1;
const IO: i32 = -2;
#[cfg(feature = "webrtc")]
const PROTOCOL: i32 = -3;
#[cfg(feature = "webrtc")]
const HASH: i32 = -4;
type Result<T> = std::result::Result<T, i32>;

unsafe fn bytes<'a>(p: *const u8, n: usize) -> Result<&'a [u8]> {
    if p.is_null() || n > isize::MAX as usize {
        return Err(INVALID);
    }
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}

#[cfg(feature = "webrtc")]
fn run(f: impl FnOnce() -> Result<()>) -> i32 {
    catch_unwind(AssertUnwindSafe(f))
        .unwrap_or(Err(INVALID))
        .err()
        .unwrap_or(0)
}

#[cfg(feature = "webrtc")]
mod direct;

pub use anyhow::Error;
pub use session::Version;
pub use session::native::api::{
    Activity, AddOptions, Client, ClientBuilder, Connection, FileInfo, MagnetLookup, Playback,
    PortMapping, QueueEntry, ResolvedMagnet, SeedLimits, Status, Torrent, TorrentInfo,
    TorrentSource, TrackerFailure, TrackerState, file_byte_range,
};
