# Z-Torrent for Rust

A BitTorrent client for an existing Tokio runtime. The safe Rust API and the managed C ABI share one torrent engine. The default build supports TCP, optional uTP, DHT, trackers, web seeds, magnets and v1, v2 and hybrid torrents. It requires a Unix platform and a native toolchain for dependencies such as AWS-LC. The [prebuilt C libraries](https://github.com/skrylnikov/z-torrent/releases) and Node bindings have transfer tests on macOS and Linux. The standalone Cargo consumer was tested on macOS arm64.

## Installation

Use Rust 2024 (tested with Rust 1.95). For a local checkout replace the crate version with a path to `crates/engine`.

```toml
[dependencies]
ztorrent-rust = "0.6.3"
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

Use `client.dht_sample(addr, None).await?` to request a BEP 51 infohash sample from one DHT endpoint.

Use `client.dht_scrape(hash).await?` to estimate seed and non-seed counts from BEP 33 Bloom filters. A missing result means no usable filters were returned. Use `client.tracker_scrape(announce_url, &[hash]).await?` for BEP 48 HTTP(S) tracker counters. Both accept 20-byte swarm IDs and run only on request. The native Node.js client exposes `dhtScrape(hash)` and `trackerScrape(announceUrl, hashes)` with hexadecimal IDs.

For BEP 44, pass one bencoded value to `DhtItem::immutable` or sign the result of `signing_bytes(&value, &salt, seq)` externally and use `DhtItem::signed`. Publish with `client.dht_put(&item, cas).await?` and read with `client.dht_get(item.target(), &salt).await?`. Use an empty salt for immutable values.

For BEP 46, use `torrent.update_value()?` as the value for `signing_bytes`. It selects the 20-byte v1 hash for v1 and hybrid torrents. For v2-only torrents it writes the full 32-byte SHA-256 in `ih`, an extension that requires a compatible reader. With an external info hash, use `update_value(info_hash)` with a 20- or 32-byte array. The truncated v2 swarm ID would be interpreted as a v1 hash.

Use `client.resolve_update(uri).await?` to check a publisher's current version. Calling `client.add(uri).await?` resolves that version once. The native Node.js client offers `dhtGet`, `dhtPut`, `publishUpdate` and `resolveUpdate`. Keep the signing key outside the session. Values expire, so applications should republish active records periodically and retain the last accepted sequence number across restarts.

### Persistent BEP 46 subscriptions

Desktop and Server accept `magnet:?xs=urn:btpk:<publisher public key in hex>&s=<optional hex salt>` through Paste magnet. Omit the entire `s` parameter for an unsalted record. Verify the publisher key before enabling automatic downloads. The original URI, including any tracker credentials, is stored in the local session database.

A client opened with `build_sqlite()` subscribes when `client.prepare_magnet(uri, None)?.download(deadline).await?` finds a verified record. The first version enters the download queue immediately. Each new hash gets its own directory under the current download directory. Existing jobs are reused. Subsequent versions wait for confirmation by default. Removing a transfer keeps the subscription. Unsubscribing leaves all files and transfers intact.

Use `client.subscriptions()` and `client.subscription_action(&id, action).await?`. Server includes subscriptions in `GET /api/torrents` and accepts authenticated `POST /api/subscriptions/{id}/{action}`. Actions are `check`, `download`, `auto`, `manual` and `unsubscribe`. The ID is the hexadecimal BEP 44 target. Sequence numbers are decimal strings in JSON.

Full nodes join a BEP 50 topic per subscription. Peers can see the listening endpoint associated with the publisher target. Signed updates follow the same confirmation policy as polling. For a separate in-memory subscription, keep the receiver returned by `client.subscribe_topic(initial)?` alive with a verified signed item as the initial value.

While running, the client checks about every 20 minutes. Full DHT nodes also refresh the signed record about once an hour. SQLite retains the last accepted subscription sequence, signed bytes and signature across restarts. The publisher's private key stays with the publisher.

### BEP 49 feeds

Call `client.seed_feed("head", FeedOptions { items: vec!["a.torrent".into()], ..Default::default() }, vec![]).await?` and publish its hash through BEP 46. Each revision can reuse complete pieces from the previous queued feed after verification. Both revisions remain available.

Use `torrent.info()?.feed` for file indices and archive links. Read the original metainfo with `torrent.feed_item(index).await?` or queue it with `client.add_feed_item(torrent.session_id(), index).await?`. Desktop and Server expose this action in the Feed tab. Server accepts authenticated `POST /api/torrents/{hash}/feed/{index}`. Automatic subscription downloads only fetch the feed itself.

For mobile discovery, `Client::builder().dht_read_only(true)` enables BEP 43. The default full DHT uses the `z-torrent-dht` crate and persists IPv4 and IPv6 contacts in `dht.json` when a state directory is configured. The read-only mode sends lookup queries only and ignores inbound DHT queries. Use `.dht(false)` to disable both modes.

For BEP 45, pass distinct local IP addresses to `ClientBuilder::dht_bind`. Each address gets an independent DHT node and a separate checkpoint. See [session settings](../../native/SESSION.md) and the [BEP support matrix](../../packages/node/docs/bep_support.md).

`torrent.status()?.partial_seed` indicates a completed selection with some missing data. Use `torrent.invalidate_piece(index).await?` to withdraw a verified piece from peers without deleting the stored bytes. Wanted pieces become eligible for download again.

## Seed and stream

`client.seed("example.bin")` creates a v1 torrent under the configured root. Use `seed_with` to choose `Version::V2` or `Version::Hybrid` and set trackers. Both use 256 KiB pieces. For new audio releases, `client.seed_with_piece_length("track.opus", Version::V2, vec![], 32 << 10).await?` lets a reader verify the first 32 KiB sooner. Read in 32 KiB chunks to avoid waiting for additional pieces at startup. Smaller pieces increase metadata size. Changing the piece length changes the info hash, so preserve the original length when recreating an existing torrent.

Share the result of `torrent.magnet()` or `torrent.metainfo()`. The client continues seeding after completion. Call `client.shutdown().await?` before exiting, including when sharing an `Arc<Client>`. A successful shutdown can be repeated safely. If saving fails, retry shutdown after fixing the storage error. The client stays closed to new work. Dropping the client alone cancels activity without a final checkpoint.

`torrent.read(file_index, offset, length).await` waits for verified pieces and returns up to 8 MiB. File indices start at zero. Use `select_files` and `select_pieces` to change the selection. Removing a torrent keeps its files. Closing the client cancels waiting reads and saves fast-resume checkpoints when a separate state directory is configured.

## Read-only seeds and restart

Use `ClientBuilder::read_only_seeds()` for immutable files, including hard links. This applies to newly created seeds. The setting is saved with each seed in `state_dir`. The client refuses to delete these files. Keep the originals unchanged while the session is running. On restart, changed pieces must verify before the seed can start. A mismatch fails restoration.

Large read-only libraries share a bounded file cache and keep idle torrents discoverable. Enable the `webrtc` feature and configure `ClientBuilder::webrtc` for batch registration. A complete public seed with one swarm ID, uploads enabled and exactly the matching tracker pair `https://tracker.z-torrent.xyz/announce` and `wss://tracker.z-torrent.xyz/` can share a single library connection. Other hosts supporting the same protocol work with the same URL pattern. Ordinary announces resume if the tracker lacks the extension or the connection stays down for five seconds.

### Initial seeding (BEP 16)

For the first publisher of a torrent with several cooperating downloaders, use `Client::builder().download_dir(root).super_seed(true).build().await?`. The default is off. Only torrents with every piece verified at registration enter this mode, including restored seeds. Check `torrent.status()?.super_seed`. Invalidating a piece ends super-seeding for that job.

Each peer sees an empty inventory followed by one piece offer. Once the receiver reports the piece, the seed waits for evidence that another peer has it before offering more. A lone downloader can stall after its first piece. Use ordinary seeding for a single recipient or clients that cannot exchange data. For normal distribution after the initial release, reopen the session with super-seeding disabled.

Applications with their own database can save the bytes from `torrent.seed_checkpoint()?` alongside the original metainfo. Pass them to `client.resume_seed(base, metainfo, snapshot, paused)`. Only load trusted local checkpoints. An empty or damaged checkpoint triggers verification. The other two return values count restored and checked pieces.

## Metadata and playback

- `torrent.playback(file)?.read(offset, length, bytes_per_second).await?` supplies a consumption rate. When the next ten seconds after the read are fully verified, the receiver starts new speculative pieces at about 1.25 times that rate across all peers. A gap restores normal request scheduling. This estimates the reserve on disk or in memory from the read cursor. It cannot see decoded media in the player.
- `client.prepare_magnet(uri, None)?.resolve().await?` retains the responding peer for registration. Save `resolved.metainfo()` before calling `resolved.register(...)`. For custom peer lists use `resolve_metainfo` and carry the returned peer into `AddOptions::peers`.
- Check a cached v1 torrent with `Client::cached_metainfo` or a v2-only torrent with `Client::verified_v2_metainfo`. Both rebuild the tracker list from the supplied magnet. Register the returned bytes directly to skip network lookup.
- For independent disk registrations, pass the lowercase 40-character swarm hash as the subfolder to `add_labeled` under the session root. Conflicting registrations stay serialized.
- `download_only()` disables file uploads and DHT announcements. Peer discovery and tracker announcements remain active.
- With `webrtc`, `low_latency()` races WebRTC with TCP and retries one unanswered download offer after three seconds when no peers are connected. Use `rtc_port_range(first, last)` for inclusive UDP ports above 1024 and `rtc_relay_only(true)` to advertise only TURN candidates.
- `tcp(false)` disables TCP. Choose `prefer_tcp_encryption()` for MSE with plaintext fallback or `require_tcp_encryption()` for MSE only. This affects TCP peers only.
- `tracker_dns_preferences(true)` enables [BEP 34](https://www.bittorrent.org/beps/bep_0034.html) for direct HTTP(S) and UDP trackers. It is off by default. DNS can change a public tracker's port or transport. HTTPS stays on HTTPS and known private torrents bypass the lookup.
- `public_trackers_only()` filters tracker IP addresses and DNS results and disables HTTP tracker redirects and proxies. It does not filter peers, web seeds or ICE servers.

## Connection recovery and diagnostics

In a local build, use `Client::builder().utp(true).utp_fast_start(true)` to
opt into faster µTP startup. The receiver reduces its delayed ACK timer from
40 to 5 ms during the first 64 KiB of each connection. The sender starts with ten
segments, slows window growth when RTT rises and limits MTU probes. Either peer can enable this
independently. The setting defaults to false and leaves transport selection,
TCP and WebRTC unchanged. Early packet counts can increase.

`Client::builder().utp(true).utp_hybrid(true)` enables the experimental
[hybrid controller](../utp/README.md) for local uploads. It starts with CUBIC
and can switch to paced BBR after 64 KiB on loss or sustained RTT growth.
It defaults to false and works with either fast start setting. To test a
download, enable it on the seed. It can increase queueing and reduce the
throughput of competing TCP flows.

The client restarts peer discovery, active connections, pending magnet lookups and enabled port forwarding after a monitoring gap of at least 15 seconds or two consecutive samples confirming a change in the local IPv4 or IPv6 source address. Route checks use local UDP sockets without sending packets. A Wi-Fi switch that keeps the same addresses can go unnoticed. Paused and queued torrents retain their state.

`client.network_restarts()` counts long pauses and route changes in that order. `torrent.activity()?.transports` reports active and cumulative connections, payload bytes and recent bytes per second for TCP, µTP and WebRTC. The counters cover the current torrent session, including disconnected peers. HTTP web seeds are excluded.

The same rows count attempts, successful handshakes, failures and cancellations separately. Average time covers successful attempts only. For TCP and µTP it starts at dial time. For WebRTC it starts when the data channel is available, excluding signaling and ICE. With µTP and peer exchange enabled, public torrents can use [BEP 55](https://www.bittorrent.org/beps/bep_0055.html) through a shared peer after a direct connection fails.

## Features

- The C ABI exports `zt_session_*` and `zt_buffer_free`. Callers of the removed `direct` feature must migrate to the session API in `ztorrent.h`.
- `webrtc` enables Rust DataChannels, UDP STUN/TURN and WS/WSS signaling with native certificate roots. Call `ClientBuilder::webrtc` with ICE URLs or an empty list for host candidates. The older `webrtc-rtc` feature remains an alias.
- Rust and C sessions use the native engine. The former `rqbit` feature has been removed. Use a fresh state directory when migrating from a legacy `session.json`.
- `bench` enables experimental storage benchmarks.

Run `cargo test --locked` to exercise local networking. See `tests/client.rs` for complete transfers.
