# Z-Torrent for Rust

A BitTorrent client for an existing Tokio runtime. The safe Rust API and the managed C ABI share one torrent engine. The default build supports TCP, optional uTP, DHT, trackers, web seeds, magnets and v1, v2 and hybrid torrents. It requires a Unix platform and a native toolchain for dependencies such as AWS-LC. The [prebuilt C libraries](https://github.com/skrylnikov/z-torrent/releases) and Node bindings have transfer tests on macOS and Linux. The standalone Cargo consumer was tested on macOS arm64.

## Installation

Use Rust 2024 (tested with Rust 1.95). For a local checkout replace the crate version with a path to `crates/engine`.

```toml
[dependencies]
ztorrent-rust = "0.4.0"
tokio = { version = "1", features = ["macros", "rt-multi-thread", "time", "net"] }
```

## Download

```no_run
use ztorrent_rust::{Client, Error};

#[tokio::main]
async fn main() -> Result<(), Error> {
    let client = Client::builder()
        .download_dir("./downloads")
        .state_dir("./state")
        .build().await?;
    let torrent = client.add_file("example.torrent").await?;
    for (index, file) in torrent.files()?.iter().enumerate() {
        println!("{index}: {} bytes in {}", file.length, file.path.display());
    }
    torrent.wait().await?;
    println!("Verified {} bytes", torrent.status()?.progress_bytes);
    client.shutdown().await?;
    Ok(())
}
```

Use `client.add(uri.as_str())` for a magnet and `client.add(bytes.as_slice())` for metainfo. Use `add_with` and `AddOptions` to set initial peers, select files or reuse existing data. The default client enables DHT and trackers. For local transfers, disable both and bind to loopback as in the integration tests. Bound magnet resolution and completion with `tokio::time::timeout` when needed.

## Seed and stream

`client.seed("example.bin")` creates a v1 torrent under the configured root. Use `seed_with` to choose `Version::V2` or `Version::Hybrid` and set trackers. Share the result of `torrent.magnet()` or `torrent.metainfo()`. The client continues seeding after completion. Call `client.shutdown().await?` before exiting, including when sharing an `Arc<Client>`. A successful shutdown can be repeated safely. If saving fails, retry shutdown after fixing the storage error. The client stays closed to new work. Dropping the client alone cancels activity without a final checkpoint.

`torrent.read(file_index, offset, length).await` waits for verified pieces and returns up to 8 MiB. File indices start at zero. Use `select_files` and `select_pieces` to change the selection. Removing a torrent keeps its files. Closing the client cancels waiting reads and saves fast-resume checkpoints when a separate state directory is configured.

## Read-only seeds and restart

Use `ClientBuilder::read_only_seeds()` for immutable files, including hard links. This applies to newly created seeds. The setting is saved with each seed in `state_dir`. The client refuses to delete these files. Keep the originals unchanged while the session is running. On restart, changed pieces must verify before the seed can start. A mismatch fails restoration.

Applications with their own database can save the bytes from `torrent.seed_checkpoint()?` alongside the original metainfo. Pass them to `client.resume_seed(base, metainfo, snapshot, paused)`. Only load trusted local checkpoints. An empty or damaged checkpoint triggers verification. The other two return values count restored and checked pieces.

## Metadata and playback

- `client.prepare_magnet(uri, None)?.resolve().await?` retains the responding peer for registration. Save `resolved.metainfo()` before calling `resolved.register(...)`. For custom peer lists use `resolve_metainfo` and carry the returned peer into `AddOptions::peers`.
- Check a cached v1 torrent with `Client::cached_metainfo` or a v2-only torrent with `Client::verified_v2_metainfo`. Both rebuild the tracker list from the supplied magnet. Register the returned bytes directly to skip network lookup.
- For independent disk registrations, pass the lowercase 40-character swarm hash as the subfolder to `add_labeled` under the session root. Conflicting registrations stay serialized.
- `download_only()` disables file uploads and DHT announcements. Peer discovery and tracker announcements remain active.
- With `webrtc`, `low_latency()` races WebRTC with TCP and retries one unanswered download offer after three seconds when no peers are connected. Use `rtc_port_range(first, last)` for inclusive UDP ports above 1024 and `rtc_relay_only(true)` to advertise only TURN candidates.
- `tcp(false)` disables TCP. Choose `prefer_tcp_encryption()` for MSE with plaintext fallback or `require_tcp_encryption()` for MSE only. This affects TCP peers only.
- `public_trackers_only()` filters tracker IP addresses and DNS results and disables HTTP tracker redirects and proxies. It does not filter peers, web seeds or ICE servers.

## Connection recovery and diagnostics

The client restarts peer discovery, active connections, pending magnet lookups and enabled port forwarding after a monitoring gap of at least 15 seconds or two consecutive samples confirming a change in the local IPv4 or IPv6 source address. Route checks use local UDP sockets without sending packets. A Wi-Fi switch that keeps the same addresses can go unnoticed. Paused and queued torrents retain their state.

`client.network_restarts()` counts long pauses and route changes in that order. `torrent.activity()?.transports` reports active and cumulative connections, payload bytes and recent bytes per second for TCP, µTP and WebRTC. The counters cover the current torrent session, including disconnected peers. HTTP web seeds are excluded.

The same rows count attempts, successful handshakes, failures and cancellations separately. Average time covers successful attempts only. For TCP and µTP it starts at dial time. For WebRTC it starts when the data channel is available, excluding signaling and ICE. With µTP and peer exchange enabled, public torrents can use [BEP 55](https://www.bittorrent.org/beps/bep_0055.html) through a shared peer after a direct connection fails.

## Features

- The C ABI exports `zt_session_*` and `zt_buffer_free`. Callers of the removed `direct` feature must migrate to the session API in `ztorrent.h`.
- `webrtc` enables Rust DataChannels, UDP STUN/TURN and WS/WSS signaling with native certificate roots. Call `ClientBuilder::webrtc` with ICE URLs or an empty list for host candidates. The older `webrtc-rtc` feature remains an alias.
- Rust and C sessions use the native engine. The former `rqbit` feature has been removed. Use a fresh state directory when migrating from a legacy `session.json`.
- `bench` enables experimental storage benchmarks.

Run `cargo test --locked` to exercise local networking. See `tests/client.rs` for complete transfers.
