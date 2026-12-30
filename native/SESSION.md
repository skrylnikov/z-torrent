# Rust torrent sessions

Build with `make -C native rust` after installing the [native prerequisites](README.md#build). The shared library exports the session API in [ztorrent_rust.h](../crates/engine/ztorrent.h). No JS process is required by the application.

The [native engine](../crates/engine/src/session/native) manages v1, v2 and hybrid torrents on disk. Z-Torrent owns the session, wire protocol, metadata exchange, piece selection, verification, storage, streaming, rate limits and restart logic. TCP, uTP, WebRTC and HTTP(S) Web Seeds share one scheduler and file store. Managed WebRTC uses rtc for ICE, DTLS and SCTP, and tokio-tungstenite for tracker sockets. The engine uses Tokio, RustCrypto and standalone crates from the [rqbit project](https://github.com/ikatson/rqbit) for trackers, magnet parsing, LAN discovery and UPnP. The [µTP transport](../crates/utp) is based on librqbit-utp 0.7.0. Keep the session open to seed.

See the [C migration guide](README.md#embedding-rust-from-c) and [performance comparison](../benchmarks/native/README.md#native-session-engine).

## Session configuration and migration

All sessions use the native engine. You can omit `engine` or pass `"engine":"native"`. The `info` command reports `native`. Passing `"engine":"rqbit"` returns an invalid configuration error.

### Migrating old sessions

A state directory containing `session.json` is rejected. To migrate, use a previous build with rqbit support to export the metainfo and close the old session. Keep the old state as a backup. Open a new session with a fresh `state_dir` and the same download directory. Add the exported metainfo with `overwrite:true` to recheck existing files. Reapply per-torrent settings as needed.

Run `make -C native rust` to build the session library. The `rust-native` and `rust-rtc` targets copy the same library to the filenames used by existing adapters. Run `make -C native test-native` for integration tests.

## Transfer behavior

- Wire peers start with a target of 16 pending 16 KiB block requests. The [scheduler](../crates/engine/src/session/native/scheduler.rs) samples active transfers over intervals of at least 200 ms and adjusts each target toward 0.5–1 second of replies, bounded to 4–128 requests and subject to the remote request limit. By default a slower sample closes one quarter of the gap to a smaller window, helping keep requests in flight across isolated delays. Growth and sessions configured with `playback_bps` use three quarters of the gap. This lets playback adjust to a slowing peer quickly. A disconnect, malformed block or failed hash releases that peer's reservations. A choke also releases them when the peers have not negotiated Fast Extension.
- Use `strategy="sequential"` (default) or `strategy="rarest"` on native `add`. Rarest-first counts connected wire peers reporting each piece through bitfields and HAVE messages. Mirrors can fill gaps with zero advertised copies. The strategy is saved on restart and returned in torrent summaries.
- Pending ABI and HTTP range reads take priority over background reservations. Their priority ends on completion, cancellation or timeout. Already issued requests may finish first.
- Once all wanted pieces are reserved or a read is waiting, another source can request a backup after 750 ms without progress. For a background wire transfer with no reported progress and multiple pieces remaining, a spare estimated to need at least 750 ms for eight blocks waits 1500 ms before duplicating a request. This extra wait is disabled during reads, read-ahead and critical ranges. A blocked reader can trigger an earlier backup. On the final piece a wire backup can start after 750 ms even with progress. With two to eight pieces in flight, an idle wire peer can also race a progressing transfer after 750 ms if the primary has delivered at least two blocks, has at least 250 ms of estimated work left and the backup is expected to take less than half that time.
- Wire backups inherit a snapshot of completed blocks and request only missing blocks. HTTP mirrors still request whole pieces. A torrent permits up to eight concurrent races. The first valid copy wins. Wire peers receive CANCEL for outstanding blocks when another source completes the piece.
- When outbound slots are full and untried addresses remain, the native downloader samples complete outbound IP seeds every three seconds. It compares recent payload bytes across two observations of the same connection. It can replace up to one eighth of the slots (minimum one), prioritizing idle peers, peers below half the best rate and seeds below 2 Mbit/s. A uniform group drops to one probe per interval after two rounds. Connected incoming peers, partial sources, HTTP mirrors and WebRTC peers are excluded. The downloader stops assigning new pieces to retiring seeds while they finish their existing reservations. Rotation can release a seed that has sent no data immediately. When the adaptive target shrinks and the session grants that full target, a peer with outstanding requests gets up to two seconds to send its first block before disconnection. This grace period does not apply when the session cuts the grant below the target. Rotation pauses during seeding, under an explicit download rate limit and near completion. No additional connection slots are opened. The session tracks up to 1024 distinct attempted addresses per active torrent run before disabling further probes.
- `download_only=true` suppresses file uploads and DHT announcements while keeping discovery enabled. `read_only_seeds=true` opens new seeds read-only, allows hard links and prevents payload deletion.
- For large immutable libraries use `read_only_seeds()` or `resume_seed`. Registration validates each file. The session caches up to 512 recently read files and evicts unused handles after 60 seconds. Reopening checks the parent directory and file stamp. Re-register changed payloads after verification. Writable downloads keep their open files.
- Idle read-only seeds remain discoverable and accept incoming handshakes. Unless a seeding limit is configured, they skip the periodic queue scan. Discovered addresses alone do not consume a seed’s peer grant. Outgoing seed probes leave a quarter of the session budget free for other connections. Each DHT instance runs up to four full-seed walks at once. Large catalogs can take longer than the usual refresh interval to announce.
- Public WebTorrent swarms share a WebSocket per tracker URL within a session, with a separate socket for library registration. Private swarms and metadata lookups use separate connections. Complete seeds answer incoming offers and leave offer creation to downloaders.
- With WebRTC and uploads enabled, complete read-only public seeds with a single swarm ID and exactly the matching HTTP(S) `/announce` and WS(S) `/` URLs can use [tracker library sessions](../apps/tracker/README.md). The engine negotiates batching on the WebSocket, keeps DHT active and restores HTTP discovery if negotiation is unsupported or the session stays offline for five seconds. The `peer_demand` event records an incoming request for a registered seed.
- `public_trackers_only=true` limits tracker connections to public addresses. HTTP tracker redirects and proxies are disabled in this mode.
- With WebRTC, `low_latency=true` starts signaling alongside IP discovery. `rtc_port_range=[26000,26255]` limits UDP binds inclusively. `rtc_relay_only=true` requires a TURN server.
- `super_seed=true` enables [BEP 16](https://www.bittorrent.org/beps/bep_0016.html) for fully verified torrents at registration. This opt-in session setting requires uploads. Each peer starts with an empty bitfield or HAVE_NONE and receives an individual HAVE. The seed restricts requests to the offered piece and waits for another peer to report it before advancing. Use this only for initial distribution among cooperating peers. A single downloader may stall. `stats.super_seed` shows whether the job is in this mode. Invalidating a piece returns the job to normal operation and closes existing super-seed exchanges.
- `upload_slots` limits the number of interested wire peers served per torrent (default 4). Free slots are reassigned immediately. During contention the scheduler reevaluates slots every 10 seconds. It favors peers providing the most bytes during downloads and peers receiving the most bytes while seeding. One slot rotates among the remaining peers.
- [Rate limits](../crates/engine/src/session/native/limit.rs) apply to payload bytes across all torrents and peers, separately for uploads and downloads. The first block can pass immediately. Each direction keeps a shared schedule with up to 8 ms of catch-up after a stall. Short waits are grouped into intervals of at least 4 ms, so instantaneous rates can fluctuate. Changing a rate wakes waiting peers and replaces that direction's schedule. Reapplying the same rate preserves its budget.
- The receiver verifies each piece before writing it. A v1 piece can cross file boundaries. The sender batches consecutive requests and reads from open files. Neither side allocates a payload-sized buffer.
- For payloads of at least 8 MiB with 64 KiB to 2 MiB pieces, the receiver groups complete pieces into background jobs. Each connection allows up to four jobs of at most 1 MiB each, or one job for a larger piece. A partial batch has a 1 ms collection target. The receiver submits it when no more replies are pending or before it waits for download budget. This lets verification run during the wait.
- Range readers can wake as soon as the relevant bytes are verified and written. Whole-download waiters wake on completion, selection changes, removal or errors. A verification batch can publish pieces individually.
- A native checkpoint stores the original metainfo and a `.ztstate` file with peer hints, selection, relative folder and pause state. By default the client scans existing data before announcing availability. Allow time for this scan when opening a session or adding existing files. Use hashes to match torrents across restarts since numeric IDs can change.

## Piece selection and read-ahead

Native piece indices start at zero and both endpoints are inclusive. Check `status.piece_count` and `status.piece_length` for the layout. File selection provides the baseline. To start with nothing selected, pass `only_files=[]` on add.

```python
job = client.call("add", raw_metainfo, only_files=[])
tid = job["id"]
client.call("select_pieces", id=tid, start=0, end=19, priority=2)
client.call("deselect_pieces", id=tid, start=5, end=9)
client.call("critical", id=tid, start=15, end=16)
```

- `select_pieces` enables the given range. Priority is a nonnegative integer, default zero. Larger values run first. A new range replaces only the intersection with existing ranges. Equal adjacent priorities merge. `deselect_pieces` excludes pieces even from selected files. Already requested pieces may still finish.
- `status.piece_ranges` reports overrides, including gaps with null priority. Each torrent accepts up to 1024 normalized overrides. These persist with disk session state. The file-level `select` command replaces the baseline and clears overrides and critical hints.
- `critical` temporarily prioritizes wanted pieces, including stalled block recovery. Set `enabled=false` to clear a range. Critical hints are session-local. By default, a pending ABI or HTTP read takes precedence, followed by critical pieces, read-ahead, positive priorities, then the ordinary sequential or rarest picker.
- `read_ahead_bytes` caps speculative scheduling after a read. Zero disables it. Without a playback rate the default is 2 MiB and consecutive reads double the window up to the byte limit or 64 subsequent pieces. A seek replaces the hint. The hint expires after two seconds without reads, stops at the file end and skips excluded pieces. Each pending reader retains independent immediate priority. `status.read_ahead` reports the inclusive candidate interval or null. Whole-piece requests can round a byte threshold up to the next piece boundary.
- Set `playback_bps` to the expected consumption rate in **bytes per second** for ABI reads and HTTP streams. The default read-ahead budget then covers 60 seconds with no 64-piece cap. For 20 Mbit/s, `playback_bps=2500000` gives 25 MB of near-term data within a 150 MB window. An explicit smaller `read_ahead_bytes` shortens the window. These are scheduling targets. They do not reserve the entire window in RAM or require a full buffer before playback starts.
- Optional `rebuffer_ms` groups repeated interruptions during sequential playback. For example, with `playback_bps=2500000` and `rebuffer_ms=5000`, a measured 15 Mbit/s supply leaves a 6.25 MB shortfall over ten seconds. On a missing read the engine can wait for that much contiguous verified data ahead, rounded to pieces and limited by file end, read-ahead and estimated capacity within the budget. The engine allows a second for rate measurement after startup or a seek. The window stays active during refill and the extra wait ends if the measured rate recovers. The timer starts at the missing read. On expiry the reader only waits for its own data. Keep the budget below the caller's timeout. Initial reads, seeks and already verified reads skip refill. A new read supersedes an older refill. Leave it disabled when the player already handles buffering.
- With deadlines enabled, pending reads and critical pieces keep precedence. The next 10 seconds after the current read come first, followed by explicit positive priorities and then the rest of the minute. The scheduler estimates playback deadlines from byte distance and refreshes the clock when the data becomes readable. A wire peer can help recover a near-term piece based on the owner's progress and estimated delivery time. Only one proactive backup runs at a time. Outstanding requests can still complete after a seek. The model assumes a single constant-rate reader per torrent.
- While the playback hint is live and extends beyond the near window, ten contiguous verified seconds after the current read trigger a shared prefetch timer. New speculative pieces are spaced by 80% of a piece's playback duration. This targets 1.25 times consumption across all peers and web seeds. Pending reads, critical pieces, positive priorities and recovery requests bypass the timer. Existing transfers continue. A gap, a seek into missing data or an expired hint restores normal scheduling. Without a playback rate the timer stays off.
- HTTP requests covering excluded pieces return 404. Request an available subrange with the Range header.

## Piece stores

Disk is the default storage for native sessions. Use one backend per session. `info.storage.kind` is `disk`, `ram` or `custom`. Each uses the same verifier, upload path, ABI reads and HTTP playback. A root directory is still required for layout metadata. Non-file stores do not create payload files. File-path `seed`, `state_dir` and fast resume require disk.

- Set `ram_bytes` to a positive byte budget to hold verified pieces in memory across torrents. `info.storage.used` and `limit` report payload bytes. This budget is separate from in-flight buffer limits. The read cache defaults off for RAM. Exceeding capacity reports a storage error. Removing a torrent releases its data once its outstanding users exit.
- For a host-managed backend use `zt_session_open_with_store` and the [C callback table](../crates/engine/ztorrent.h). Rust copies the table. The application owns the context and must keep it and both functions valid until close returns. Calls are synchronous, may run concurrently on worker threads and must never reenter the session or unwind through the ABI. Buffer pointers are valid only during the call. Keep callbacks short.
- Key pieces by the 20-byte primary swarm ID and zero-based piece index. Writes receive one complete verified piece, including short file tails and excluding v2 alignment gaps. Reads must fill exactly the requested subrange. Return zero on success, one for missing data on read, or a negative code on failure. The host owns retention and deletion. Use `add` with metainfo and `overwrite=true` to verify an existing store and seed its valid data. With overwrite disabled the session starts with no verified pieces.
- In the [Python binding](../bindings/python/session.py), pass `store=object` with methods `read(swarm, index, offset, length)` returning bytes or None and `write(swarm, index, data)` raising on failure. Use a context manager so the callback objects stay alive until close. See the [integration tests](../tests/native/streaming.py) for a complete example.

## Local piece reuse

[BEP 38](https://www.bittorrent.org/beps/bep_0038.html) applies when adding a public torrent to fresh disk files. The engine merges `similar` (20-byte hashes) and `collections` (UTF-8 names) inside and outside `info`. It keeps up to 256 hints per torrent and accepts names up to 256 bytes. A match in either direction or a shared collection lets the engine check registered public jobs for matching verified pieces. Complete files can also supply ranges by BEP 47 digest or filename when piece boundaries differ. The engine verifies each wanted piece against the destination metainfo before writing an independent copy. Existing files opened with `overwrite` use the ordinary verification scan.

`stats.reused_bytes` counts locally reused file bytes at registration, excluding virtual padding. It includes reuse between feed revisions. Network totals and ratios remain independent. SQLite retains hints in the original metainfo and the counter in the saved job options. Desktop and Server show the counter in the torrent overview.

## Fast resume and memory

Set `fast_resume=true` with a private `state_dir` for the native engine to reuse verification results after a clean close. Keep the download files under the session's exclusive control. A snapshot assumes reliable filesystem timestamps and trusted local state. Leave this option off to rehash everything on each open.

On close, the engine waits for writes and atomically replaces a checksummed `.ztresume` file containing the verified piece map and file identities. On restart it compares device, inode, length, modification time and change time. If any file differs it checks all pieces touching that file, including shared pieces. The snapshot is consumed on open. A missing, incomplete or incompatible snapshot triggers a full scan. An interrupted session can still recover through the ordinary scan. Inspect `status.stats.resumed_pieces` and `checked_pieces` for reused verified pieces and attempted checks at initialization.

- `buffer_bytes` defaults to 64 MiB. All torrents, including Web Seeds, share this budget for piece assembly and verification jobs. It must fit the largest piece to download, with a minimum of 16 KiB. Waiting peers wake when buffers return. The pool reuses up to 128 idle allocations totaling at most 8 MiB within this budget.
- `cache_bytes` defaults to 8 MiB. Set zero to disable caching or use at least 64 KiB. Uploads, HTTP playback and ABI reads share verified pages up to 64 KiB each. FIFO eviction limits the cache to the configured bytes and 8192 pages. Removing a torrent clears its pages.
- `info.memory` reports `buffer_limit`, `active_bytes`, `peak_active_bytes`, `idle_bytes`, `waits`, `cache_limit`, `cache_bytes`, `hits`, `misses` and `evictions`. Process memory also includes transport queues, open reads, in-flight cache misses, metadata, initialization scans, runtime and allocator overhead.

For example, to limit the download pool to 16 MiB and the read cache to 2 MiB, use these session options.

```json
{
  "root": "/data/files",
  "state_dir": "/data/state",
  "fast_resume": true,
  "buffer_bytes": 16777216,
  "cache_bytes": 2097152
}
```

## Wire extensions and TCP encryption

The native session negotiates [Fast Extension (BEP 6)](https://www.bittorrent.org/beps/bep_0006.html) per connection. It supports HAVE ALL, HAVE NONE, SUGGEST PIECE, ALLOWED FAST and REJECT REQUEST. A choke keeps outstanding Fast requests alive until a piece or a rejection arrives. A rejection releases the piece for reassignment. IPv4 peers receive up to ten allowed pieces derived from their address and swarm ID. These pieces may be served outside the ordinary upload slots. The session upload budget still applies.

The native [Z-Torrent DHT](../crates/dht) handles [BEP 5](https://www.bittorrent.org/beps/bep_0005.html) and [BEP 32](https://www.bittorrent.org/beps/bep_0032.html) on one UDP socket by default. In full mode the client answers queries, verifies contacts and maintains separate IPv4 and IPv6 routing tables. With `state_dir` it saves the node ID, bound port, contacts and recent peer announcements to `dht.json` every minute and on shutdown. Existing snapshots are accepted. Tokens expire in memory and are discarded on restart. An explicit `dht_port` overrides the saved port.

For [BEP 45](https://www.bittorrent.org/beps/bep_0045.html), supply `dht_bind` as an ordered array of distinct local IP addresses without ports. Desktop and Server read the same list from the comma-separated `ZT_DHT_BIND` environment variable at startup. Rust exposes `ClientBuilder::dht_bind` and `Client::dht_addresses()`. Node.js accepts `native.dht_bind`. Omit the list or leave it empty to retain the default. Explicit addresses must be available locally. Binding failures stop startup. IPv4-only mode rejects IPv6 addresses.

Each address has its own node ID, routing state, transactions, tokens and `dht-<ip>.json` checkpoint (IPv6 colons become underscores). The default `dht.json` stays separate. `info.dht.sockets` lists each address with its own stats. The first entry supplies the legacy `addr` and `stats` fields and handles scrape, item operations and topic subscriptions. Peer discovery uses every socket with staggered starts. Only addresses covered by the peer listener announce torrents. Each additional address exposes another endpoint to DHT peers and adds network traffic. DHT binding does not restrict outgoing peer or tracker connections.

For [BEP 42](https://www.bittorrent.org/beps/bep_0042.html), the node updates its ID per address family when at least three distinct IPv4 /24 or IPv6 /48 networks agree on the external IP and hold a majority of recent votes. Public nodes with mismatched IDs can still provide peer addresses. Only matching IDs count towards lookup completion or receive announces. A swarm with only legacy nodes may therefore be discoverable without accepting our announcement.

[BEP 33](https://www.bittorrent.org/beps/bep_0033.html) uses `seed=1` for fully verified torrents and `noseed=1` to prefer downloaders when seeding. A partial seed does not claim to have the entire torrent. Scrapes run on demand. DHT estimates count IP addresses, so multiple clients behind the same NAT may be counted once. [BEP 48](https://www.bittorrent.org/beps/bep_0048.html) requests HTTP tracker counters independently of DHT. Use the original announce URL including any passkey. Scrape requests send the requested hashes to that tracker.

[BEP 51](https://www.bittorrent.org/beps/bep_0051.html) lets full DHT nodes return up to 24 random infohashes from their peer store. For larger sets, nodes reuse a sample for 300 seconds. A small or empty store returns all its keys with interval zero. The source is accepted peer announcements, separate from the local torrent queue and BEP 44 items. Read-only nodes can request samples but never serve them.

Use Rust `client.dht_sample(addr, None).await?` or Node.js `await client.dhtSample(addr)` for a single endpoint. The optional target selects nearby contacts. The sample itself is independent of the target. An unsupported or unresponsive node yields `null` in JSON. A valid empty sample contains `samples: []`. The client enforces the returned interval per endpoint, rejects overlapping requests and does not automatically traverse contacts, fetch metadata or queue downloads. Treat all reported data as unverified.

### Local DHT catalog

Desktop and Server can opt into a separate local catalog through the Rust SQLite builder, e.g. `builder.catalog_mib(16).build_sqlite().await?`. Zero disables the feature. The worker waits 15 seconds between attempts and holds up to 24 candidate hashes in memory. Every fourth cycle it checks one existing entry via BEP 33 if its last attempt was over an hour ago, starting with unchecked entries. It queries verified routing contacts for new samples and requests metadata from public peers without announcing a download. Peers can see the client's IP and the requested hash. Only verified, non-private v1 or hybrid metadata yields an entry. The catalog retains the v1 hash, name, size, file count, insertion and check times, and approximate seed and peer counts. It never schedules a payload transfer.

`client.search_catalog(query).await?` matches a literal substring of a lowercased name or hash and returns the newest ten matches. `client.catalog_view(query).await?` returns up to 50 matches, the total number of entries, the number of retained entries added in the last hour, and the database size and limit in bytes. An empty query shows the latest additions. Search never triggers a network lookup. The quota applies to `catalog.db` in the session state directory, including its indexes. SQLite may use additional temporary journal space. Eviction removes entries with zero reported seeds and peers first, then entries with unknown availability, then the least populated swarms. Older rows lose ties. Missing replies and estimates older than 24 hours count as unknown. Disabling the catalog leaves the file in place. To erase it, stop the application and remove only `catalog.db`.

Z-Torrent Server publishes the latest catalog results as [BEP 36 torrent RSS feeds](../apps/server/README.md#torrent-rss-feeds). Feed requests require server authentication and do not start transfers.

### RSS and URL subscriptions

SQLite clients can call `client.subscribe_rss(url).await?` to follow an RSS 2.0 channel ([BEP 36](https://www.bittorrent.org/beps/bep_0036.html)). The client prefers BitTorrent enclosures and accepts a magnet or an explicit .torrent link as a fallback. It honors the feed TTL in seconds with a 60-second minimum and a 20-minute default. A feed holds up to 50 choices and remembers the last 256 selected GUIDs or link identities. Selecting a link starts a regular torrent download, which can contact trackers and peers.

For v1 and hybrid torrents, `TorrentInfo.update_host` identifies an optional [BEP 39](https://www.bittorrent.org/beps/bep_0039.html) endpoint. After explicit opt-in via `client.follow_updates(id).await?`, the engine sends a GET request with the current hexadecimal `info_hash` to the signed publisher URL when present, otherwise to the URL in the info dictionary. The origin can see the hash and client IP. Polling runs every 20 minutes until a different valid torrent arrives. Updates wait in SQLite for approval by default. Selecting it downloads into a separate hash directory and continues following an embedded URL only on the same origin. For a different origin, opt in again from the new torrent.

Both use `client.subscriptions()`. Web entries include `items` as pairs of opaque action tokens and titles. Call `client.subscription_action(id, action)` with `check`, `take-<token>` or `unsubscribe`. Unsubscribing preserves existing transfers. The engine allows up to 16 web subscriptions and limits each response to 2 MiB. URLs and pending metadata live in `session.db` outside the catalog quota. Protect this database if links include private query parameters. Feed requests use direct HTTP(S) connections to public addresses without redirects or authorization headers.

### Torrent signatures

Create signed torrents locally with the [Node.js publisher CLI or API](../packages/node/docs/create/README.md#publisher-signatures).

The SQLite-enabled Rust engine verifies [BEP 35](https://www.bittorrent.org/beps/bep_0035.html) RSA PKCS#1 v1.5 signatures over the original bencoded info dictionary followed by the signer's optional info dictionary. It accepts SHA-256 and the [reference tool's legacy SHA-1 format](https://github.com/bittorrent/ut-signing-tool). Verification uses canonical dictionaries, up to 16 signatures in a 256 KiB block, and DER X.509 certificates up to 16 KiB. Certificates must be current and permit digital signatures if they declare key usage. The verifier uses the embedded certificate or the publisher certificate when omitted.

`TorrentInfo.signatures` lists verified algorithms and SHA-256 certificate fingerprints. An empty list means no signature could be verified. An absent list means no signatures were supplied. A valid signature binds the signed data to a key. The client does not authenticate domain ownership, build certificate chains, check revocation or assess file safety.

A new BEP 39 subscription pins the exact DER certificate from `info.originator` when the initial torrent carries a valid RSA/SHA-256 signature by that publisher. Further updates to this subscription must verify under the same certificate. Only the publisher's signed `update-url` can override the ordinary URL. Compare `Subscription.publisher` with a fingerprint obtained independently before choosing `auto`. Use `manual` to turn automatic downloads off. The switch applies to future updates. Already pending updates still require confirmation. Legacy SHA-1 signatures alone and unsigned RSS feeds never enable automatic downloads.

Automatic downloads discard unsigned trackers, web seeds and peer hints. Private updates switch the subscription back to manual approval. Subscriptions saved before signature support stay manual until recreated.

### DHT items and subscriptions

[BEP 44](https://www.bittorrent.org/beps/bep_0044.html) stores public bencoded values on full DHT nodes. Each node keeps up to 512 items in memory for two hours after the last accepted write or identical signed refresh. Restarting clears this store. The session verifies the target and Ed25519 signature on reads and verifies signatures before publishing or storing mutable values. A successful write reports the number of acknowledgements. Concurrent writes can succeed on different subsets of nodes. CAS checks apply independently at each node.

[BEP 46](https://www.bittorrent.org/beps/bep_0046.html) uses `magnet:?xs=urn:btpk:<64 hex digits>&s=<hex salt>`. Omit `s` for unsalted items. Supply the publisher key from a trusted source. For v1 and hybrid torrents, sign `d2:ih20:` followed by the raw 20-byte v1 hash and `e`. For v2-only torrents, the extension uses `d2:ih32:` followed by the full 32-byte SHA-256 and `e`. This resolves to `xt=urn:btmh:1220…` and requires a reader supporting the extension. Both `resolve` and `add` look up this pointer before exchanging torrent metadata. Each call uses a specific version. Use `resolve_update` to poll for changes without registering a transfer. The session rejects older or conflicting versions of the same pointer until restart. Keep the highest sequence number in your application for protection across restarts. Polling, publishing and refreshing are explicit operations. No background job changes existing downloads.

Full nodes publishing signed BEP 46 values also join the [BEP 50](https://www.bittorrent.org/beps/bep_0050.html) topic for 30 seconds. SQLite subscriptions stay joined until unsubscribe or shutdown. This announces the DHT endpoint under the mutable target hash. Other participants can associate your IP with that topic. Read-only nodes rely on polling.

[BEP 47](https://www.bittorrent.org/beps/bep_0047.html) file entries can include `attributes` with `hidden`, `executable`, `sha1` (hex) and `symlink` (torrent-relative target). Links must reference regular files inside the torrent. The engine uses empty placeholders and never grants execute permissions based on these hints.

For a [BEP 49](https://www.bittorrent.org/beps/bep_0049.html) feed, pass `feed={"items":["first.torrent","second.torrent"]}` to `seed` with a directory under the session root. The read-only v1 seed preserves the specified order and pads items to piece boundaries. Optional fields are `prev`, `archive_next` (torrent magnets), `source` (BEP 46 magnet) and `archive` (boolean). Archives exclude `prev` and `source`. The output `feed.items` contains zero-based file indices. Embedded links are informational. Select each nested torrent explicitly.

Set `dht_read_only=true` to use [BEP 43](https://www.bittorrent.org/beps/bep_0043.html). The session sends only `get_peers` and `get` queries with `ro=1`, ignores incoming queries and never announces to DHT. It leaves `dht.json` untouched. Each lookup starts from bootstrap hosts, follows public IPv4 and IPv6 contacts and queries up to 32 endpoints per round. Active lookups repeat after five minutes. There is no persistent routing table in this mode, so the routing table counts are zero. `dht=false` takes precedence. Tracker announces and peer uploads are independent.

For [BEP 21](https://www.bittorrent.org/beps/bep_0021.html), `stats.finished` means the current selection has finished. The native Node adapter maps this to `torrent.done`. Check `stats.partial_seed` or `torrent.partialSeed` to distinguish a partial seed. When all wanted pieces are verified and the client holds some but not all data, `stats.partial_seed` becomes true. The peer advertises `upload_only` and uses `event=paused` on HTTP and WebSocket announces ([BEP 21](https://www.bittorrent.org/beps/bep_0021.html)). The session stays active. UDP uses the ordinary update event.

Call `client.call("invalidate_piece", id=tid, index=i)` to revoke verification of a zero-based piece. The command returns `{"changed":true}` on the first withdrawal. It clears the cached pages and sends [BEP 54](https://www.bittorrent.org/beps/bep_0054.html) to peers that negotiated `lt_donthave`. Other peers disconnect to refresh availability. Read-only seeds reject this command. Stored bytes remain on disk and a future scan can verify them again. Deselect the piece first to prevent immediate downloading.

When an `announce-list` is present, it supersedes `announce`. The client shuffles URLs within each tier and keeps using a successful tracker until it fails. Public torrents with both IP and WebSocket trackers retain parallel discovery for WebRTC fallback. Private torrents use one tracker at a time across transports and retire existing peers on failover. Once private metadata is known, the session discards initial peer hints and rejects `add_peer`. Magnet lookup runs before that point. Use the original metainfo for private torrents.

For [BEP 7](https://www.bittorrent.org/beps/bep_0007.html), a dual-stack listener (`[::]:0`) announces to both address families of a direct HTTP(S) or UDP tracker. Each family uses one OS-selected source and the same tracker key. One successful family is enough. An explicit local IP binds tracker traffic to that source. HTTP proxies select their own destination. HTTP responses can include compact `peers6` or IPv6 addresses in dictionaries. UDP returns peers of the request family only.

An HTTP(S) tracker can supply a packed IPv4 or IPv6 address in [BEP 24](https://www.bittorrent.org/beps/bep_0024.html) `external ip`. The client accepts public addresses as hints for that torrent alone. An explicitly bound public IP or a recent DHT consensus takes precedence. Private torrents ignore DHT observations.

[BEP 40](https://www.bittorrent.org/beps/bep_0040.html) ranks outbound IP candidates within 250 ms groups of effective waiting time, including the existing preference for proven routes. Higher CRC32-C ranks win. Rank also breaks ties between similarly contributing peers when a torrent loses slots. Unknown addresses receive a neutral rank. The session's playback and bandwidth budgets are independent of this ranking.

HTTP(S) announce and scrape honor [BEP 31](https://www.bittorrent.org/beps/bep_0031.html) `retry in` on a failure. A positive integer or decimal string sets a delay in minutes. `never` disables the query for the session. Announce restrictions apply per tracker and swarm and survive pause, resume and tracker rotation. Explicit scrape requests have a separate delay for each scrape URL and hash list. Up to 4096 active restrictions are retained in memory.

Set `tracker_dns_preferences=true` or call `Client::builder().tracker_dns_preferences(true)` for [BEP 34](https://www.bittorrent.org/beps/bep_0034.html). The default is off. DNS TXT records can move a public tracker to another port or transport on the same host. An explicitly listed endpoint stays in use. An empty `BITTORRENT` list disables the host. A denied announce reports failure for the original tracker so tier rotation can continue. HTTP(S) scrapes only consider TCP entries.

Only the root and `/announce` paths without credentials, queries or fragments can be rewritten. HTTPS stays on HTTPS. Private torrents, IP literals, WebSocket trackers and proxied requests skip TXT resolution. Magnet discovery can start before the private flag is known. The resolver uses the system DNS configuration, caches up to 256 entries and limits outstanding lookups to 32. Missing records, resolver errors, saturation and a two-second timeout preserve the original endpoint.

UDP announces include the tracker path and query in BEP 41 URLData. UDP sends these values in cleartext. Use HTTPS for confidential tracker credentials.

For v1 multi-file torrents, BEP 47 entries with the `p` attribute occupy zero-filled ranges. They contribute to piece hashes but have no disk files or entries in the session file list. Select files by the indices returned by the session.

[Peer exchange (BEP 11)](https://www.bittorrent.org/beps/bep_0011.html) is enabled by default on incoming and outgoing IP connections to public torrents. Set `ut_pex=false` to disable it. The client exchanges IPv4 and IPv6 additions and removals, using advertised ports for incoming TCP and observed endpoints for µTP. It sends at most one update per minute per peer. Private torrents, WebRTC endpoints and HTTP mirrors are excluded. Withdrawals only remove the referring peer's hints. A peer can introduce new addresses even when DHT and trackers are off.

[Holepunch (BEP 55)](https://www.bittorrent.org/beps/bep_0055.html) is available on public IP swarms with PEX and µTP enabled. If a direct handshake fails, the client can ask a connected peer that supplied the address through PEX to arrange simultaneous µTP attempts. The relay exchanges endpoints only. It never forwards payload. Requests are rate limited and use the existing peer budget and block list. The client declines targets outside public address space or on ports below 1024. NAT behavior can still prevent a connection.

Set `tcp_encryption` on session open. It affects both magnet metadata and TCP payload connections.

| Mode            | Outgoing TCP                                               | Incoming TCP   |
| --------------- | ---------------------------------------------------------- | -------------- |
| `off` (default) | Plaintext                                                  | Plaintext      |
| `preferred`     | Try MSE/PE and reconnect in plaintext if negotiation fails | Accept both    |
| `required`      | Require MSE/PE                                             | Require MSE/PE |

MSE/PE uses the legacy BitTorrent DH and RC4 wire format through AWS-LC for interoperability. Treat this as obfuscation. It provides no peer authentication. The option only covers TCP. uTP, WebRTC, Web Seeds and discovery retain their own transport settings. To restrict payload exchange to MSE, leave `utp`, `webrtc` and `web_seeds` disabled.

## NAT-PMP

Set `nat_pmp=true` to request IPv4 port forwarding via [NAT-PMP](https://www.rfc-editor.org/rfc/rfc6886.html). It defaults off. The native engine uses the default IPv4 gateway on port 5351, or an explicit `nat_pmp_gateway` such as `192.168.1.1:5351`. Use a reachable IPv4 bind address or a wildcard. Choose either NAT-PMP or UPnP.

The session requests TCP for TCP peers and UDP for uTP. The HTTP server and DHT socket are excluded. Session open waits for the initial mapping and fails if the gateway cannot grant a common external port or the specified `announce_port`. Otherwise the granted port becomes `info.announce_port`. The client renews at half the shortest lease time. Check `info.nat_pmp.active` for renewal failures. On close the client sends best-effort deletion requests. A gateway response alone does not establish public reachability.

## BitTorrent v2 and hybrid

Use `version="v2"` or `version="hybrid"` in the native `seed` command for a single file or directory. The default remains `"v1"`. The [BEP 52 implementation](../crates/engine/src/session/native/v2.rs) builds SHA-256 Merkle trees from 16 KiB blocks and stores a piece layer for each file larger than a piece. For example, with an existing directory named `bundle` under the session root, use the following calls.

```python
job = client.call("seed", path="bundle", version="hybrid", piece_length=262144)
print(job["magnet"])
metadata = client.call("metainfo", id=job["id"])
```

- `inspect`, `add`, `list`, `status` and `seed` report `version`. The 40-character `hash` identifies the primary swarm. For v1 and hybrid this is SHA-1. For pure v2 it is the first 20 bytes of the SHA-256 info hash. Both v2 and hybrid include the full 64-character `hash_v2` and support `btmh:1220…` magnets. Hybrid announces under both swarm IDs. For magnets with both hashes, the client tries v2 first and falls back to v1 on each IP endpoint. This avoids simultaneous handshakes with the same peer ID.
- The session verifies the original info bytes against every identifier in the magnet. For a hybrid magnet with only `btih`, it derives the v2 swarm ID from the verified info bytes and reconnects to the same IP peer under that ID when it needs piece layers. It checks the layers against the file roots, then verifies each downloaded piece. A hybrid piece must pass both SHA-1 and SHA-256 checks. Resolving a multi-piece v2 or hybrid magnet requires a peer that serves the relevant hash layers. A complete torrent file also works with legacy v1 peers in a hybrid swarm.
- File indices refer to real files, including zero-length files. Offsets are piece-aligned for v2 and hybrid. Generated padding takes no disk space and is excluded from file lists and progress totals. For hybrid, use the indices returned by `status` when selecting files since other APIs may include padding entries.
- Native limits include 64 MiB of metainfo, 8 MiB for peer-supplied info dictionaries, 65,536 files and 2,097,152 pieces for v2 and hybrid. Empty torrents and symlinks are unsupported.

## Web Seeds and HTTP playback

The native session has two independent options. Both default to off.

- Set `web_seeds=true` to download from HTTP(S) mirrors in the [BEP 17](https://www.bittorrent.org/beps/bep_0017.html) `httpseeds` list, BEP 19 `url-list` (string or list), magnet `ws` or `as` parameters, or the `url_list` array on `add`. Enable this only for trusted inputs. Mirror URLs and redirects can reach local services. URLs can be included in exported metainfo, magnets and checkpoints.
- Set `http_listen="127.0.0.1:0"` to serve selected files on a local port. Read `info.http_base` for the assigned endpoint and `status.files[i].stream_url` for the full URL. Paths follow the JS client's `/z-torrent/<hash>/<encoded file path>` convention. Keep the session open during playback.

BEP 17 endpoints receive the binary info hash as a percent-encoded `info_hash` and a zero-based `piece`. Hybrid downloads can also request a `ranges` prefix to skip alignment padding. The client preserves existing query parameters and ignores endpoints that already define these protocol keys. It accepts HTTP 200 with the exact requested length, verifies the piece and honors HTTP 503 delays given as ASCII seconds (minimum one second). Other failures use increasing retry delays. BEP 17 redirects are rejected. The two formats share a 16-source limit and `web_seed_count`. Only BEP 19 URLs appear as `ws` in generated magnets.

For example, using the [Python binding](../bindings/python/session.py) with a trusted torrent and only Web Seeds enabled:

```python
from pathlib import Path
from session import Session

with Session("downloads", engine="native", tcp=False, web_seeds=True,
             http_listen="127.0.0.1:0", dht=False, trackers=False) as client:
    job = client.call("add", Path("demo.torrent").read_bytes())
    status = client.call("status", id=job["id"])
    print(status["files"][0]["stream_url"])
    input("Press Enter to close the session.")
```

Mirrors supply payloads. Magnet resolution still requires a metadata peer. For a single file, pass the exact file URL or a base ending in `/`. For a directory, the client appends the torrent name and file path to the base. Use up to 16 distinct HTTP(S) URLs without embedded credentials. `seed` can publish mirrors even when mirror downloads are disabled. Supplying `url_list` preserves the info hash.

Each mirror requests one piece at a time, splitting ranges at file boundaries. Up to two mirrors per torrent and eight per session can fetch concurrently, subject to the peer limit. Downloads share piece reservations, verification and the download budget with wire peers. A failed transfer releases the piece and retries with backoff.

The loopback server supports GET, HEAD, OPTIONS and one byte range per request. A seek prioritizes missing pieces. GET waits up to 60 seconds per chunk and serves only verified bytes. An unavailable first chunk returns 503, and a later failure interrupts the stream. HEAD returns headers immediately. Invalid ranges return 416. Removed torrents and unselected files return 404. Local playback reads bypass the peer upload limit.

For browser playback, allow one exact origin with `http_origin="https://player.example"` (no trailing slash). The server checks Host and Origin. The browser may also require permission to reach loopback addresses. The Chromium integration test uses a page served on 127.0.0.1 at a different port. Local clients without an Origin header can read selected files if they know the URL. There is no authentication.

## Browser peers

Enable `webrtc` on the native engine and include a common WebTorrent tracker in the torrent or magnet. For example, with a WebSocket tracker on the local machine and a file named `demo.bin` under the session root, this Python code creates a v1 magnet for the browser client.

```python
from pathlib import Path
from session import Session

with Session(Path.home() / "zt-files", engine="native", webrtc=True, dht=False) as client:
    job = client.call("seed", path="demo.bin", trackers=["ws://127.0.0.1:8000"])
    print(job["magnet"])
    input("Press Enter to stop seeding")
```

For downloads, pass the browser's magnet to `add`. Both `resolve` and `add` can retrieve BEP 9 metadata over WebRTC. A lookup uses a temporary peer ID and disconnects after verifying the info hash. The download then announces under the session peer ID. `peers` reports `conn_kind: "webrtc"` and keys of the form `webrtc:<hex peer ID>`. The host never has to forward SDP or ICE messages.

- The session tries up to four distinct WS/WSS URLs per swarm from the first 64 tracker entries. It refreshes announces at the tracker's interval (5–1800 seconds), handles offers, answers and additional remote ICE candidates, and reconnects with delays of 1–60 seconds. Established peer channels survive a tracker disconnect. Pausing or removing a torrent stops its signaling tasks.
- ICE uses local candidates by default. To add discovery and relaying, pass e.g. `ice_servers=["stun:stun.example.org:3478", "turn:user:password@turn.example.org:3478?transport=udp"]`. Use URL-encoded credentials. Keep these values private. The client tries configured servers in order, keeping the first successful STUN mapping and UDP TURN allocation. It accepts up to two TURN entries and limits gathering to two seconds per server and eight seconds total. The session rejects TURN over TCP or TLS. It allows up to 16 server entries and 64 active or negotiating WebRTC channels in total.
- For WebRTC only, set `tcp=false`, `utp=false` and `webrtc=true`. This disables IP peer listeners, DHT, LAN discovery, UPnP and HTTP(S)/UDP tracker announces. ICE opens its own sockets and can advertise local addresses even with a loopback `listen` setting. ICE supports numeric IPv4 UDP candidates. Use a WSS tracker with a trusted certificate for secure browser origins.

### Rust DataChannel

Build with `make -C native rust-rtc` and set `ZT_RTC_BUILD=1` for Python, or enable
the Cargo feature `webrtc`. Managed sessions report `rtc` or null in
`info.webrtc_backend`.

Each peer uses one UDP socket. The client offers the IPv4 address used to
reach the tracker, using the default IPv4 route for loopback or IPv6 trackers.
Set `rtc_host` to pin a local IPv4 address for host-only tests without ICE servers.

With both transports enabled, an unknown endpoint gets a 250 ms TCP head start.
A failed attempt starts the alternative immediately. Each attempt includes
the BitTorrent handshake and any configured TCP encryption negotiation.
The first valid response for the requested swarm wins and cancels the other
attempt. Magnet lookups also require BEP 10 support. The session remembers up to 1024 working
endpoints for ten minutes since the last handshake or payload sample. Network
recovery clears this cache. With both transports enabled the client compares
smoothed handshake time, estimated time to download 256 KiB and recent failures.
It gives the preferred transport twice its smoothed handshake time as a head
start (100–250 ms). Cancelled attempts do not count as failures.

During unlimited outbound downloads the client samples peers with outstanding
requests every three seconds. Two consecutive stalls or drops below both
250,000 B/s and one third of the previous rate trigger an alternate handshake
at most once per minute per address. The original socket continues transferring
during the probe. The client switches only if the alternate handshake succeeds
and the original peer has delivered no more data during the probe. This does
not change user limits, peer slots or file selection.

Failures back off from 3 to 48 seconds for downloads. Magnet metadata requests
retry after 1, 4 and 16 seconds without occupying a slot during the wait.

For mixed tracker lists, WebTorrent waits 750 ms. Active downloads with IP
peers defer signaling until the last IP peer disconnects, the download finishes,
or two consecutive three-second windows fall short of the playback rate
(250,000 B/s for background downloads or unknown playback rate). The threshold
is capped at 80% of a configured download limit. Metadata lookups can use WebRTC after the initial delay.
WS/WSS-only tracker lists start signaling immediately.

The default send queue pauses above 512 KiB outstanding and resumes at
256 KiB. To test adaptive thresholds, add `"rtc_adaptive":true` or call
`.rtc_adaptive(true)` on the Rust builder with `rtc_host` set. Only opted-in
senders in the same process targeting the same selected IPv4 address share
a budget. Separate IPs keep independent budgets. Several clients behind a
NAT may share an address, and separate processes cannot coordinate.

The sender samples released SCTP bytes every 50 ms, smooths the rate and
samples the nominated ICE pair's RTT once per second. It starts with an
equal share of 512 KiB and allows space for two estimated round trips plus
one 64 KiB frame, capped at 512 KiB per sender. The resume threshold is half
the high threshold. A single sender or missing RTT keeps the fixed limits.
Senders expire after 250 ms without bulk writes. The last write can cross
the threshold by up to one negotiated message. These are flow-control
thresholds, not limits on total session memory.

For adaptive sessions, `info.rtc_window` reports cumulative `samples`,
`peak_senders`, `min_high_bytes`, `peak_outstanding_bytes` and the most
recent measured `last_ice_rtt_ms`. Missing measurements are null.

Run `make -C native test-rtc-session` with the Node tracker, browser bundle
and Playwright Chromium installed. The harness picks the first non-internal
IPv4 address unless overridden with `ZT_RTC_HOST`. See the
[benchmark instructions](../benchmarks/native/README.md#rust-webrtc-sessions).

## Example

Run Python with `bindings/python` on the module search path. The [ctypes binding](../bindings/python/session.py) mirrors the C calls. This example contacts the public DHT and any trackers in the magnet. Use a public torrent you have permission to share.

```python
from pathlib import Path
from session import Session

def download(magnet):
    base = Path.home() / "zt-example"
    with Session(base / "files", state_dir=str(base / "state")) as client:
        torrent = client.call("add", magnet=magnet, timeout_ms=90000)
        tid = torrent["id"]
        details = client.call("status", id=tid)
        print(details["files"])
        first = client.call("read", id=tid, file=0, offset=0, length=65536)
        print("Read", len(first), "bytes")
        return client.call("wait", id=tid, timeout_ms=3600000)
```

For metainfo on disk use `client.call("add", Path("test.torrent").read_bytes())`. To inspect a magnet before choosing files, call `resolve`, pass the resulting bytes to `inspect`, then use those same bytes for `add` with `only_files=[0]`. Supply known peers again if automatic discovery is disabled.

## Events and live statistics

Set `include_stats: true` on `events` to receive a `torrents` array of `{id, stats}` for all current torrents, even on an empty page. Stats are sampled after reading the journal and can reflect newer changes. Advance the cursor only from the event page.

Use the native `events` command to read a session history on a worker thread. Each subscriber owns its cursor. For example, after opening a session, this Python function returns the cursor to pass to the next call.

```python
def read_events(client, cursor=0):
    page = client.call("events", after=cursor, limit=64, wait=True, timeout_ms=30000)
    if page["lost"]:
        print("Refresh current state", client.call("list"))
    for event in page["events"]:
        print(event["seq"], event["id"], event["type"])
    return page["cursor"]
```

The session retains the last 512 events. The default `after=0` reads from the beginning. A page contains up to `limit` events (1–512, default 64), the last returned sequence number in `cursor` and the number of skipped records in `lost`. Start over at zero on session restart. A future cursor is invalid. With `wait=false` (default), an empty page returns immediately. With `wait=true`, the call sleeps until an event arrives, the ABI deadline expires (code -5) or the session is cancelled (-6). A timeout leaves the caller's cursor unchanged.

- `added` reports `hash`, `paused` and `finished` after metadata resolution and initialization, including restored torrents. Already complete seeds report `finished=true` here.
- `progress` reports verified `progress_bytes` and selected `remaining_bytes` at most once per 250 ms per torrent. `done` reports a transition to complete for the current selection. Changing the selection can start a new download.
- `paused`, `resumed`, `selection_changed`, `removed` and storage `error` describe torrent changes. `error` includes a message. Ordinary command errors still return through the calling thread.
- `peer_added` and `peer_removed` acknowledge address changes. `peer_connected` and `peer_disconnected` report wire connections with `addr` and `transport`. A disconnect can arrive after a pause or removal.

The per-torrent `stats` in `list` and `status` include the following fields. Transfer counters start at zero on each session open. Verified file progress can survive a restart.

| Field                              | Meaning                                                                                                                                                                                            |
| ---------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `download_bps`, `upload_bps`       | Approximate payload bytes per second over the last second, using 250 ms buckets. The same names in `info.limits` refer to configured limits.                                                       |
| `received_bytes`, `uploaded_bytes` | Payload traffic across connections, including Web Seed downloads. Received bytes can include retries.                                                                                              |
| `remaining_bytes`, `eta_seconds`   | Bytes in missing pieces required by the selection, including shared boundary pieces. ETA rounds up to seconds. It is zero on completion and null when paused, in error or without a download rate. |
| `ratio`                            | Uploaded bytes divided by received bytes, falling back to the full torrent size when nothing has been received, as in the JS client.                                                               |
| `num_peers`                        | Current entries in the active `peers` map, including active Web Seeds.                                                                                                                             |

## Managing IP peers

Use `client.call("add_peer", id=tid, addr="127.0.0.1:6881")` or `client.call("remove_peer", id=tid, addr="127.0.0.1:6881")` on a native torrent. Use bracketed IPv6 addresses. The result includes `changed`, which is false for duplicate requests. Check `peers` for `manual` addresses, `suppressed` addresses and live connections.

Manual addresses persist with `state_dir`. The client attempts connections while the torrent needs data and a slot is available. Adding an address does not guarantee a connection. Removing an exact socket address drops its manual hint and requests cancellation of its connection. Rediscovery of that address is suppressed for this torrent until added again or the session ends. Wait for a disconnect event or check the live map before reconnecting. An incoming peer can reconnect from another source port. WebRTC IDs and Web Seed URLs are outside these IP commands.

## Lifetime and ownership

- Call `zt_session_open` with a UTF-8 JSON object and a writable handle slot. On success it returns an empty buffer and a session handle. On failure the handle is null.
- Call `zt_session_call` on a host worker thread with a UTF-8 JSON command, optional binary input and a positive millisecond timeout. Use explicit byte lengths without trailing NULs. JSON input is limited to 1 MiB, binary input to 64 MiB. Keep all inputs immutable for the duration of the call. Use NULL with zero length for absent binary input.
- Supply a separate writable `zt_buffer` for each call. Success returns 0 and either JSON or the raw bytes described below. An error returns a negative code and UTF-8 diagnostics. Free every output with `zt_buffer_free(&out)` after consuming it, including errors. Avoid logging diagnostics or tracker URLs with credentials.
- Calls block while the runtime continues transferring. Concurrent reads and status queries are supported. Serialize mutations to each torrent in the host. A timeout ends the wait. An already started change or download can continue. Check `list` or `status` before retrying.
- To interrupt pending calls use `zt_session_cancel` from another thread. Cancellation is permanent. Join all callers before `zt_session_close`. Close exactly once per handle and allow time for disk and network shutdown. Pass handles only to their originating library.

| Code | Meaning                                                            |
| ---- | ------------------------------------------------------------------ |
| -1   | Invalid JSON, missing argument or invalid buffer length or timeout |
| -2   | Configuration, command, metadata, storage or network error         |
| -5   | Deadline expired                                                   |
| -6   | Session cancelled                                                  |

## Open options

Only `root` is required. Use a dedicated writable directory without symlinks. Keep seed files stable during use. Run untrusted workloads under a restricted OS account. The library can initiate connections to addresses supplied by torrents and peers.

| JSON fields                                  | Meaning and defaults                                                                                                                                                                                                  |
| -------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `root`                                       | Absolute download directory. Created if needed.                                                                                                                                                                       |
| `ram_bytes`                                  | Optional [RAM store](#piece-stores) payload limit.                                                                                                                                                                    |
| `rebuffer_ms`                                | Optional native refill budget in milliseconds. Defaults to 0 (off). Requires `playback_bps` and enabled read-ahead when positive.                                                                                     |
| `playback_bps`                               | Optional native playback rate in bytes per second, positive integer.                                                                                                                                                  |
| `read_ahead_bytes`                           | Native [streaming hint](#piece-selection-and-read-ahead) size. Defaults to 60 seconds at the playback rate or 2 MiB without a rate.                                                                                   |
| `state_dir`                                  | Optional absolute directory separate from the download tree. Enables session storage, resume and DHT state. Reuse the same pair of directories across restarts. Keep state private and exclusive to one session.      |
| `fast_resume`, `buffer_bytes`, `cache_bytes` | Native [fast resume and memory](#fast-resume-and-memory) settings. Defaults are off, 64 MiB and 8 MiB.                                                                                                                |
| `listen`, `ipv4_only`                        | Peer socket address, default `[::]:0`. Set `ipv4_only` to true for IPv4. Use `info` to obtain the assigned port.                                                                                                      |
| `tcp`, `utp`                                 | TCP defaults on, uTP off. Enable at least one of TCP, uTP, WebRTC or Web Seeds.                                                                                                                                       |
| `utp_fast_start`                             | Off by default. With `utp=true`, ACK within 5 ms for the first 64 KiB, start CUBIC at ten segments, slow growth as RTT rises and limit MTU probes. Each peer can opt in independently.                                |
| `utp_hybrid`                                 | Experimental, off by default. With `utp=true`, local uploads can switch from CUBIC to BBR after 64 KiB on loss or sustained RTT growth. Independent of `utp_fast_start`.                                              |
| `tcp_encryption`, `ut_pex`                   | Native TCP encryption mode (default `off`) and peer exchange (default on). See [wire extensions](#wire-extensions-and-tcp-encryption).                                                                                |
| `nat_pmp`, `nat_pmp_gateway`                 | Native [NAT-PMP](#nat-pmp) mapping (default off) and optional IPv4 gateway socket address.                                                                                                                            |
| `webrtc`, `ice_servers`                      | WebRTC defaults off and requires trackers. Optional array of STUN and UDP TURN URLs, empty by default. See [Browser peers](#browser-peers).                                                                           |
| `web_seeds`                                  | Native HTTP(S) mirror downloads, default off.                                                                                                                                                                         |
| `http_listen`, `http_origin`                 | Optional native loopback listener and allowed browser origin. See [HTTP playback](#web-seeds-and-http-playback).                                                                                                      |
| `announce_port`, `upnp`                      | Override the advertised peer port, e.g. for port forwarding or loopback tests. UPnP port forwarding defaults off.                                                                                                     |
| `dht`, `dht_port`, `dht_bind`, `bootstrap`   | DHT defaults on with public bootstrap nodes. Optional separate UDP port and array of bootstrap addresses such as `["127.0.0.1:6881"]`. DHT has its own wildcard socket. The TCP listen address does not restrict DHT. |
| `trackers`, `local_discovery`                | HTTP(S) and UDP trackers default on. LAN discovery defaults off. See [peer exchange](#wire-extensions-and-tcp-encryption) for independent PEX settings.                                                               |
| `workers`, `peer_limit`                      | 1–32 runtime worker threads, default 2. Omit the native peer limit for adaptive 48/64/96/128 per torrent. A positive override fixes the target, capped at 512.                                                        |
| `session_peer_limit`                         | Native only. Positive session-wide connection budget, default 256. Also applies when `peer_limit` is set.                                                                                                             |
| `super_seed`                                 | Enable BEP 16 for initial distribution of verified seeds. Defaults to false.                                                                                                                                          |
| `upload_slots`                               | Native upload slots per torrent, 1–512, default 4.                                                                                                                                                                    |
| `download_bps`, `upload_bps`                 | Bytes per second across the session. Use null for unlimited or an integer from 16384 through 4294967295.                                                                                                              |

Automatic peer selection makes one early check 500 ms after the connection
manager starts. It can jump from 48 to 96 or 128 when all slots are occupied,
at least 40 peers have delivered 32 KiB each, and estimated aggregate speed
averages at most 3 Mbit/s per such peer. Each extra slot needs a candidate,
an unassigned piece and spare session capacity. A fixed peer limit, a download
rate cap, active reads or read-ahead skip this fast start.

After a successful jump with continuing demand, the engine tests one step
down. It restores the higher target if measured throughput falls by more
than 5% during that check and the download remains unsaturated.

Native sessions review peer demand once per second. The regular controller skips
the first sample because connection setup can depress its rate. The early
check above runs independently. A full downloading torrent
with spare candidates and unassigned work can try the next step. After two
ticks it needs about 8% more throughput to keep the increase. Otherwise it
steps back and waits 15 ticks before probing again. Reaching 90% of the
configured download rate or the playback rate during a read can also reduce
the target. During contention, active reads and read-ahead have weight two,
other torrents weight one. Peers can finish pending requests as grants shrink.

`info.peer_limit` is null in automatic mode. `info.peer_slots_used` includes
outbound connection attempts, admitted incoming and WebRTC peers, and active
web seed transfers. Incoming handshakes occur before admission. Compare
`stats.peer_target` with the current grant `stats.peer_limit` and the live
count `stats.num_peers` on each torrent.

For a local test with trusted explicit peers use `{"root":"/tmp/zt-files","listen":"127.0.0.1:0","ipv4_only":true,"dht":false,"trackers":false}`. Peer exchange can introduce further addresses. Use OS network isolation when necessary. Magnet lookup starts before the private flag is known. For private torrents use the original metainfo and disable DHT and LAN discovery. For private torrents prefer an explicit list of trusted trackers.

## Commands

Send a JSON object such as `{"op":"status","id":0}`. Torrent IDs come from `add`, `seed` or `list`. File indices are zero-based. Commands return JSON unless marked binary.

| Operation                                      | Fields and result                                                                                                                                                                                                                                                                                                                     |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `events`                                       | Optional `after`, `limit` and `wait` for the native [session history](#events-and-live-statistics).                                                                                                                                                                                                                                   |
| `add_peer`, `remove_peer`                      | Native [IP peer controls](#managing-ip-peers) with `id` and `addr`.                                                                                                                                                                                                                                                                   |
| `info`                                         | Engine, peer listener, advertised port, rate limits, DHT address and stats if enabled. Native sessions also report `webrtc`, `web_seeds`, `http_base`, `upload_slots`, `tcp_encryption`, `ut_pex` and `nat_pmp`.                                                                                                                      |
| `dht_get`                                      | `hash` is the 40-digit BEP 44 target. Supply the same optional hex `salt` used for signing. Returns `null` or `hash` and hex `value` with `key`, `salt`, `sig` and integer `seq` for signed items.                                                                                                                                    |
| `dht_put`                                      | Binary payload is one canonical bencoded value up to 1000 bytes. Omit parameters for immutable items. Mutable writes require hex Ed25519 `key` and `sig`, integer `seq`, optional hex `salt` (up to 64 bytes) and optional expected sequence `cas`. Returns `hash` and `stored`. Read-only sessions reject writes.                    |
| `feed_item`                                    | `id`, `file` from `feed.items`. Returns binary metainfo after piece, file digest and layout checks (64 MiB limit).                                                                                                                                                                                                                    |
| `resolve_update`                               | `magnet` is a BEP 46 link. Returns verified `hash` (40 or 64 hex digits), `seq` and a pinned `magnet`.                                                                                                                                                                                                                                |
| `dht_sample`                                   | `addr` is a numeric DHT socket address. Optional `target` is 40 hex digits (default random). Returns `id`, `interval` in seconds, `num` stored keys, `samples` as hex hashes and `nodes` with `id` and `addr`, or null.                                                                                                               |
| `dht_scrape`                                   | `hash` is a 40-digit hexadecimal swarm ID. Returns estimated `seeds`, `peers` (non-seeds) and `responses` (usable filter pairs), or `null` if no filters were available. Known private swarms are rejected.                                                                                                                           |
| `tracker_scrape`                               | HTTP(S) `announce` URL and `hashes` (1–64 hex swarm IDs). Returns a map keyed by the hashes present in the reply with `complete`, `incomplete`, `downloaded` and optional `downloaders`.                                                                                                                                              |
| `discover`                                     | `hash` is a 40-digit hexadecimal swarm ID. Returns up to 64 unique DHT peer addresses collected for 250 ms after the first result. A peer may have only part of the torrent.                                                                                                                                                          |
| `resolve`                                      | `magnet` with `btih`, `btmh:1220…` or both and optional `peers` array of socket addresses. Returns binary torrent metadata without registering a download. Pass it to `add`, as in [example.c](../bindings/c/example.c).                                                                                                              |
| `inspect`                                      | Pass raw torrent bytes as binary input. Returns hash, name, private flag, target folder and file list without registering a download.                                                                                                                                                                                                 |
| `add`                                          | Supply either raw torrent bytes as binary input or `magnet`. Optional `peers`, `only_files`, `paused`, `overwrite` and native `url_list` and `strategy`. Existing files require explicit `overwrite:true` for verification and reuse. Returns the torrent summary after metadata resolution. Initialization can still be in progress. |
| `seed`                                         | `path` to a file or directory under the root. Optional `trackers` and native `url_list` URL arrays and `piece_length` power of two from 16 KiB through 16 MiB. Optional `version` is `v1` (default), `v2` or `hybrid`. Returns a summary with a magnet.                                                                               |
| `list`                                         | Array of summaries including `id`, `hash`, `name` and `stats`. Use `stats.state`, `stats.error`, `stats.progress_bytes` and `stats.finished` to monitor progress.                                                                                                                                                                     |
| `status`                                       | `id`. Adds `folder`, `only_files` and `files` with relative paths, lengths, torrent offsets and `stream_url` when HTTP is enabled.                                                                                                                                                                                                    |
| `peers`                                        | `id`. Active peer addresses, transports and per-peer counters for a live torrent. `fast` and `mse` show negotiated modes. `request_window` reports the current target in blocks (0 for mirrors). Active mirrors use `webseed:<index>` and `conn_kind="webseed"`.                                                                      |
| `metainfo`                                     | `id`. Returns binary torrent bytes.                                                                                                                                                                                                                                                                                                   |
| `read`                                         | `id`, `file`, byte `offset` within the file and `length` up to 8 MiB. Waits for the requested range and returns binary data clipped at EOF. Use successive calls for larger streams.                                                                                                                                                  |
| `select_pieces`, `deselect_pieces`, `critical` | Native [inclusive piece ranges](#piece-selection-and-read-ahead) with `id`, `start`, `end`.                                                                                                                                                                                                                                           |
| `select`                                       | `id` and `files` index array replace the selection after initialization. Pieces shared with adjacent files may include bytes outside the selection.                                                                                                                                                                                   |
| `wait`                                         | `id`. Waits for completion of the selected files and returns a summary.                                                                                                                                                                                                                                                               |
| `pause`, `resume`, `remove`                    | `id`. Removal unregisters the torrent and keeps payload files.                                                                                                                                                                                                                                                                        |
| `limits`                                       | Replaces both session rates. Omitted rates become unlimited. Returns the new limits.                                                                                                                                                                                                                                                  |

## Coverage

After building the [workspace clients](README.md#test-and-measure), run `make -C native test-session`. The [test](../tests/native/session.mjs) uses local JS DHT nodes, a JS tracker and a Node seed. Python drives the Rust ABI, including concurrent sources, IPv4 PEX hints, corrupt and interrupted peers, out-of-order replies, forced uTP, partial restart, cancellation and range reads. `make -C native test` also exercises the Rust session against Chromium.

Run `make -C native test-wire` for [Fast Extension, PEX, simulated NAT-PMP and MSE tests](../tests/native/wire.py) plus [encrypted TCP transfers with Node](../tests/native/mse.mjs) using v1, v2 and hybrid magnets generated by the JS client. Both session builds include these tests.

The [scheduler tests](../tests/native/scheduler.py) use local TCP peers with controlled availability and delayed replies. Both `test-native` and `test-session` run them. To run them separately after `make -C native rust-native`, use `ZT_RUST_NATIVE_ONLY=1 python3 tests/native/scheduler.py` from the repository root.

Run `make -C native test-http` for [HTTP range, selection, mixed TCP and mirror downloads, and retry tests](../tests/native/http_session.py). The [JS tests](../tests/native/http-session.mjs) pass data from a Node server through Rust to Node and Chromium Web Seed clients for v1, v2 and hybrid torrents.

Run `make -C native test-webrtc-session` to exercise the [managed API](../tests/native/webrtc.py) against a local tracker, Chromium and Node. This is included in `test-native`. The test requires at least 32 KiB each from TCP and WebRTC on one torrent, compares the full file, exchanges magnets in both directions and forces a tracker reconnect and reannounce. To exercise a local UDP TURN server, set `ZT_TEST_TURN_PORT` to its port on 127.0.0.1 with test credentials `test` / `local`. This forces Chromium to use relay candidates and checks that Rust advertises a relay candidate.

For a WSS test, set `ZT_TEST_WSS_CERT` and `ZT_TEST_WSS_KEY` to PEM files for 127.0.0.1 and set `SSL_CERT_FILE` for the test process to the issuing CA bundle. The Rust session connects over WSS while Chromium uses the same tracker over local WS.

Run `make -C native test-v2` for the [multi-file tests](../tests/native/v2.mjs). These compare JS and Rust metadata, fetch magnets spanning multiple hash requests, reject mismatched hashes, check partial selection and repair data after a restart. The browser suite tests v2 and hybrid magnets in both directions. With the optional libtorrent Python bindings in `node_modules/.interop-venv` or a Python executable specified by `INTEROP_PYTHON`, run `make -C native test-v2-rasterbar` for bidirectional multi-file transfers with encryption disabled and required.

Local tests do not establish public DHT reachability, HTTPS tracker behavior, LAN discovery, UPnP, actual NAT-PMP gateway behavior or NAT traversal.
