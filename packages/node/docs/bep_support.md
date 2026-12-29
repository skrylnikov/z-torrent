# BitTorrent protocol support

Use this matrix to choose a runtime for the current source tree. The [official BEP index](https://www.bittorrent.org/beps/bep_0000.html) groups 13 proposals as Accepted and 29 as Draft. Z-Torrent implements at least part of all 13 Accepted proposals and 28 Draft proposals across the project. BEP 30 is the remaining gap in those groups. The counts include application features and opt-in functionality. They do not measure protocol conformance.

**Node JS** uses the JavaScript engine. **Rust** covers the native session used by Rust applications, the C ABI, Node's Rust adapter, Desktop and Server. A native feature may require a build flag or a direct session call. **Browser** uses the shared JS core with WebRTC and WebSocket signaling. A dash means the feature is unavailable in that runtime. Specific operations indicate limited support.

- [Node engine selection](../README.md#choosing-an-engine) · [Browser setup](../../browser/README.md) · [Rust session settings](../../../native/SESSION.md) · [Interoperability tests](../../../docs/interop.md)
- [Tracker options](tracker/README.md) · [DHT limits and identity](dht/README.md) · [Torrent creation](create/README.md) · [File selection and eviction](#partial-downloads-and-piece-eviction)

## Accepted proposals

| BEP                                                 | Feature                 | Node JS           | Rust           | Browser                |
| --------------------------------------------------- | ----------------------- | ----------------- | -------------- | ---------------------- |
| [5](https://www.bittorrent.org/beps/bep_0005.html)  | Mainline DHT            | Yes               | Yes            | —                      |
| [6](https://www.bittorrent.org/beps/bep_0006.html)  | Fast extension          | Yes               | Yes            | Yes                    |
| [9](https://www.bittorrent.org/beps/bep_0009.html)  | Metadata exchange       | Yes               | Yes            | Yes                    |
| [10](https://www.bittorrent.org/beps/bep_0010.html) | Extension protocol      | Yes               | Yes            | Yes                    |
| [11](https://www.bittorrent.org/beps/bep_0011.html) | Peer exchange           | IP peers          | IP peers       | No IP dialing          |
| [12](https://www.bittorrent.org/beps/bep_0012.html) | Tracker tiers           | Yes               | Yes            | WebSocket tiers        |
| [14](https://www.bittorrent.org/beps/bep_0014.html) | Local service discovery | Yes               | Yes            | —                      |
| [15](https://www.bittorrent.org/beps/bep_0015.html) | UDP trackers            | Client and server | Announce       | —                      |
| [19](https://www.bittorrent.org/beps/bep_0019.html) | GetRight web seeds      | HTTP(S)           | Opt-in HTTP(S) | HTTP(S) with CORS      |
| [23](https://www.bittorrent.org/beps/bep_0023.html) | Compact peer lists      | Client and server | Client         | —                      |
| [27](https://www.bittorrent.org/beps/bep_0027.html) | Private torrents        | Yes               | Yes            | Tracker-only discovery |
| [29](https://www.bittorrent.org/beps/bep_0029.html) | µTP                     | Optional binding  | Built in       | —                      |
| [55](https://www.bittorrent.org/beps/bep_0055.html) | Holepunch               | IPv4, PEX and µTP | PEX and µTP    | —                      |

## Draft proposals

| BEP                                                 | Feature                   | Node JS                   | Rust                            | Browser                  |
| --------------------------------------------------- | ------------------------- | ------------------------- | ------------------------------- | ------------------------ |
| [7](https://www.bittorrent.org/beps/bep_0007.html)  | IPv6 trackers             | HTTP(S) and UDP           | HTTP(S) and UDP                 | —                        |
| [16](https://www.bittorrent.org/beps/bep_0016.html) | Super-seeding             | Opt-in                    | Opt-in                          | Complete store, opt-in   |
| [17](https://www.bittorrent.org/beps/bep_0017.html) | Hoffman web seeds         | HTTP(S) piece endpoint    | Opt-in HTTP(S)                  | HTTP(S) with CORS        |
| [21](https://www.bittorrent.org/beps/bep_0021.html) | Partial seeds             | Client and tracker        | Client                          | Peer and WS updates      |
| [24](https://www.bittorrent.org/beps/bep_0024.html) | Tracker external IP       | HTTP client and server    | HTTP client                     | —                        |
| [30](https://www.bittorrent.org/beps/bep_0030.html) | Legacy Merkle torrents    | —                         | —                               | —                        |
| [31](https://www.bittorrent.org/beps/bep_0031.html) | Tracker retry interval    | HTTP(S)                   | HTTP(S)                         | —                        |
| [32](https://www.bittorrent.org/beps/bep_0032.html) | IPv6 DHT                  | Dual stack                | Dual stack                      | —                        |
| [33](https://www.bittorrent.org/beps/bep_0033.html) | DHT scrape                | Estimates                 | Estimates                       | —                        |
| [34](https://www.bittorrent.org/beps/bep_0034.html) | DNS tracker preferences   | Opt-in                    | Opt-in                          | —                        |
| [35](https://www.bittorrent.org/beps/bep_0035.html) | Torrent signatures        | Create and parse          | Verify with SQLite              | Parse records            |
| [36](https://www.bittorrent.org/beps/bep_0036.html) | Torrent RSS feeds         | —                         | SQLite reader, Server publisher | —                        |
| [38](https://www.bittorrent.org/beps/bep_0038.html) | Local data reuse          | Verified copies           | Verified copies                 | Shared core, same client |
| [39](https://www.bittorrent.org/beps/bep_0039.html) | Updates via feed URL      | Create signed URL         | SQLite subscriptions            | Parse metadata           |
| [40](https://www.bittorrent.org/beps/bep_0040.html) | Canonical peer priority   | IP peers                  | IP peers                        | —                        |
| [41](https://www.bittorrent.org/beps/bep_0041.html) | UDP tracker extensions    | URLData client and server | URLData client                  | —                        |
| [42](https://www.bittorrent.org/beps/bep_0042.html) | DHT node ID security      | IPv4 and IPv6             | IPv4 and IPv6                   | —                        |
| [43](https://www.bittorrent.org/beps/bep_0043.html) | Read-only DHT             | Opt-in                    | Opt-in                          | —                        |
| [44](https://www.bittorrent.org/beps/bep_0044.html) | DHT data store            | Mutable and immutable     | Mutable and immutable           | —                        |
| [45](https://www.bittorrent.org/beps/bep_0045.html) | Multiple DHT addresses    | —                         | Independent sockets             | —                        |
| [46](https://www.bittorrent.org/beps/bep_0046.html) | DHT torrent updates       | Resolve, publish, follow  | Resolve, publish, follow        | Parse publisher key      |
| [47](https://www.bittorrent.org/beps/bep_0047.html) | Padding and attributes    | Padding and metadata      | Padding and metadata            | Padding and metadata     |
| [48](https://www.bittorrent.org/beps/bep_0048.html) | Tracker scrape            | HTTP(S), UDP, WS          | HTTP(S)                         | WS                       |
| [49](https://www.bittorrent.org/beps/bep_0049.html) | Distributed torrent feeds | Create and read           | Create and read                 | Read items               |
| [50](https://www.bittorrent.org/beps/bep_0050.html) | Publish and subscribe     | Signed topics             | Signed topics                   | —                        |
| [51](https://www.bittorrent.org/beps/bep_0051.html) | DHT infohash sampling     | Query and serve           | Query and serve                 | —                        |
| [52](https://www.bittorrent.org/beps/bep_0052.html) | BitTorrent v2 and hybrid  | Yes                       | Yes                             | WebRTC                   |
| [53](https://www.bittorrent.org/beps/bep_0053.html) | Magnet file selection     | Yes                       | Yes                             | Yes                      |
| [54](https://www.bittorrent.org/beps/bep_0054.html) | Piece withdrawal          | Send and receive          | Send and receive                | Send and receive         |

## Choosing a discovery path

- Public IP swarms can use trackers, DHT, local discovery and PEX. Public torrents with mixed IP and WebSocket trackers can keep WebRTC signaling active during IP discovery. Browser peers need a common signaling tracker and a WebRTC-capable peer.
- Known private torrents use their declared trackers. With a magnet the private flag may arrive after discovery starts. Use trusted metainfo when the hash must stay private.
- [DNS tracker preferences](tracker/README.md#dns-tracker-preferences) are off by default. DNS can change a public tracker's port or transport. HTTPS stays on HTTPS. No TXT lookup is needed for IP literals or WebSocket trackers.
- [DHT scrapes](dht/README.md#dht-scrapes) estimate swarm size. Tracker scrapes report the selected tracker's counters. A BEP 51 sample contains info hashes from one DHT node and carries a minimum interval for the next query.

## Partial downloads and piece eviction

Magnet `so=0,2-4` selects file indices 0, 2, 3 and 4. File indices and piece indices are different. A boundary piece can cover bytes from adjacent files.

JS emits `idle` when the selection finishes and reserves `done` for a complete torrent. Native `stats.finished` and the Rust Node adapter’s `done` refer to the current selection. A partial seed holds some verified data and has finished its selection while the torrent remains incomplete. Peers receive `upload_only` changes. HTTP and WebSocket announces carry `event=paused` with the actual bytes left. UDP uses a regular update. Selecting missing content resumes downloading. The partial flag is independent of a user pause.

Use `torrent.partialSeed` and `torrent.invalidatePiece(index)` on concrete Node clients or in the browser. The native session exposes `stats.partial_seed` and `invalidate_piece`. After a store evicts a verified piece, withdraw it so peers stop requesting it. Deselect it first to keep it evicted. Otherwise it can download again. The call does not delete the backing file. Native read-only seeds reject withdrawal. Peers without BEP 54 support are disconnected to clear stale availability.

## Formats and publishing

- BEP 52 uses SHA-256 Merkle trees. BEP 30 uses a separate legacy format. For a hybrid magnet, include both `btih` and `btmh` to identify both swarms. Padding is handled internally. Symlink metadata does not create filesystem links.
- [Signed torrent creation](create/README.md#publisher-signatures) and native verification are separate operations. [Desktop](../../../apps/desktop/README.md#creating-a-signed-torrent) and [Server](../../../apps/server/README.md#creating-a-signed-torrent) also offer a single-file signing workflow. RSS and signed URL subscriptions require SQLite support.
- [Distributed torrent feeds](api.md#distributed-torrent-feeds) contain torrent files. The caller chooses which items to add. [DHT updates](dht/README.md#signed-torrent-updates) point to a revision. Signed push topics require a writable DHT and advertise the participant's endpoint.
