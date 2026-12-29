# Rust engine dependency audit

Dependency cleanup in [ztorrent-rust 0.3.0](../crates/engine/Cargo.toml) relative to `eafab4b8` on
macOS arm64 with Rust 1.101.0. The engine uses its own lockfile. Desktop,
Server and extensions can select additional features through their workspaces.

## Changes after this snapshot

The counts below refer to the 0.3.0 audit. The current [engine manifest](../crates/engine/Cargo.toml) uses the workspace [Z-Torrent DHT](../crates/dht) for peer and item discovery. It also includes Hickory for BEP 34 TXT lookups. DNS preferences are disabled by default at runtime. Inspect the current graph with `cargo tree --locked --manifest-path crates/engine/Cargo.toml`.

## Feature costs

Each count includes distinct external package name/version pairs in the
selected graph, excluding the engine. Normal edges include proc macros.
The last column also includes build dependencies. Development dependencies
and dependencies for other targets are excluded.

| Features      | Direct normal | All normal before | All normal now | Normal + build now |
| ------------- | ------------: | ----------------: | -------------: | -----------------: |
| Default       |            33 |               197 |            187 |                196 |
| sqlite        |            34 |               204 |            194 |                204 |
| bench         |            35 |               199 |            189 |                199 |
| webrtc        |            35 |               283 |            273 |                286 |
| webrtc,sqlite |            36 |               290 |            280 |                294 |
| bench,webrtc  |            37 |               285 |            275 |                288 |

## Which rqbit components remain?

The standalone `librqbit` backend and its Cargo feature have been removed.
The [Makefile](../native/Makefile) builds one WebRTC library for the standard,
native and RTC filenames. The previous standard build included 333 normal
packages compared with 273 now. The [Node packer](../bindings/node/pack.py)
already selected the native variant. Existing `session.json` directories
require [manual migration](../native/SESSION.md#migrating-old-sessions).

The audited version used seven standalone rqbit crates directly. The default
graph also includes `librqbit-buffers`, `librqbit-clone-to-owned` and `librqbit-sha1-wrapper`
transitively. Runtime switches leave these dependencies compiled in.

| Direct crate under the `librqbit-` prefix | Native use                                                                                                         | Other consumers in the default graph |
| ----------------------------------------- | ------------------------------------------------------------------------------------------------------------------ | ------------------------------------ |
| core                                      | [Magnets and identifiers](../crates/engine/src/session/native/mod.rs), compact tracker peers                       | dht, lsd                             |
| bencode                                   | [HTTP tracker responses](../crates/engine/src/session/native/announce/tracker_comms_http.rs)                       | core, dht                            |
| dualstack-sockets                         | [UDP tracker sockets](../crates/engine/src/session/native/announce/tracker_comms_udp.rs)                           | dht, lsd, upnp, utp                  |
| dht                                       | [Peer discovery and persistent routing state](../crates/engine/src/session/native/startup.rs), shared Id20 imports | Engine only                          |
| utp                                       | [uTP sockets and streams](../crates/engine/src/session/native/network.rs)                                          | Engine only                          |
| lsd                                       | [Local peer discovery](../crates/engine/src/session/native/startup.rs)                                             | Engine only                          |
| upnp                                      | [SSDP discovery](../crates/engine/src/session/native/ports.rs) and port forwarding                                 | Engine only                          |

DHT, uTP, UPnP and local discovery remain part of the default build.
Replacing the tracker parser alone would leave bencode and buffers in
the graph through core and DHT.

## Release library sizes

Bytes for the macOS dynamic library, excluding the Node adapter. The
release profile uses thin LTO and one codegen unit. The last column
measures a separate copy with local symbols removed.

| Build                                             |    Release | After `strip -x` |
| ------------------------------------------------- | ---------: | ---------------: |
| Previous standard library (webrtc,rqbit)          | 18,206,472 |       14,149,336 |
| Previous native library (webrtc)                  | 13,638,392 |       10,690,272 |
| After removing the compatibility backend (webrtc) | 13,620,440 |       10,673,728 |
| Current standard and native library (webrtc)      | 13,619,528 |       10,673,728 |

## Applied cleanup

Removed `serde_with` and `urlencoding` from the engine manifest. The root
lockfile lost 12 package versions, with no upgrades. Removing the
compatibility backend also dropped 79 entries from the engine lockfile
(442 to 363), including both packages, `librqbit-peer-protocol` and
`librqbit-tracker-comms`.

- The [tracker monitor](../crates/engine/src/session/native/announce/tracker_comms.rs)
  uses Tokio's bounded channel and `futures` to poll the receiver and tracker
  requests together. This drops `async-stream` and `async-stream-impl`
  from the standalone engine lockfile (363 to 361). Server and Extension
  Manager still depend on `async-stream` in the root workspace.
- The HTTP tracker imports `ByteBuf` from `bencode`. This removes the
  direct dependency on `librqbit-buffers`, which remains transitively.
- In the [HTTP tracker](../crates/engine/src/session/native/announce/tracker_comms_http.rs),
  derive Serde deserialization directly for `IpAddr` in dictionary peers.
  This removes `serde_with` and six other packages from the default graph.
- Reuse `percent-encoding` for binary tracker IDs. Leave only ASCII letters,
  digits and `-._~` unescaped. The HTTP file path encoder allows additional
  characters. Decode [TURN credentials](../crates/engine/src/session/native/rtc/ice.rs)
  with `percent_decode_str(...).decode_utf8()?` to preserve UTF-8 errors.
- Keep `itertools` for the two peer iterator variants. Removing the direct
  declaration alone would leave it in `librqbit-core`. Keep `walkdir` for
  ordered traversal and storage scans. Reimplementing traversal would save
  two packages and require separate handling of links and I/O failures.

The engine passed 81 unit tests, 12 integration tests and one documentation
test with `cargo test --locked --all-features` on Rust 1.101.0. Coverage
includes draining a bounded peer queue, tracker cancellation, legacy
state rejection, dictionary peers, compact peers, binary
tracker IDs and local TURN authentication. The Node packaging workflow
uses Rust 1.95.0, so its release artifacts can differ from these measurements.

## Reproduction

Run in `crates/engine` with the repository toolchain. Repeat with an empty
feature list for the default graph. Use `eafab4b8` for the previous builds.
Set `CARGO_TARGET_DIR` to an isolated
directory before building. Count unique first and second fields of the tree
output after skipping the root. Add `--depth 1` for direct counts.

```sh
export MACOSX_DEPLOYMENT_TARGET=15.0
export CARGO_TARGET_DIR="$(mktemp -d)"
features=webrtc
cargo tree --locked -e normal --prefix none --features "$features"
cargo tree --locked -e normal,build --prefix none --features "$features"
cargo build --locked --release --lib --features "$features"
lib="$CARGO_TARGET_DIR/release/libztorrent_rust.dylib"
strip -x -o "$lib.stripped" "$lib"
wc -c "$lib" "$lib.stripped"
```
