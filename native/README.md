# Z-Torrent native engines

Use [ztorrent-rust](https://crates.io/crates/ztorrent-rust) with Tokio, [@z-torrent/native](../bindings/node/loader/README.md) with Node.js or the [shared library and C header](https://github.com/skrylnikov/z-torrent/releases) with a host language. Keep the libraries in the same directory. The binary archives include the Rust engine with WebRTC support. Blood is a separate source-only experiment.

The [Rust session API](SESSION.md) defaults to the [Z-Torrent engine](../crates/engine/src/session/native) for new sessions. It runs multiple v1, [v2 and hybrid](SESSION.md#bittorrent-v2-and-hybrid) torrents over TCP, uTP and opt-in [WebRTC](SESSION.md#browser-peers), discovers peers through DHT and trackers, retrieves magnet metadata, supports [Web Seeds and loopback HTTP playback](SESSION.md#web-seeds-and-http-playback) and streams verified ranges during downloads. See [wire extensions and TCP encryption](SESSION.md#wire-extensions-and-tcp-encryption) and [NAT-PMP](SESSION.md#nat-pmp) for session options. It includes a [Python binding](../bindings/python/session.py).

The native session supports [piece priorities and adaptive read-ahead](SESSION.md#piece-selection-and-read-ahead). Choose [disk, bounded RAM or a host-provided piece store](SESSION.md#piece-stores). See the [streaming tests](../tests/native/streaming.py) for examples using the Python binding.

## Protocol settings

See the [runtime comparison](../packages/node/docs/bep_support.md) and [native session reference](SESSION.md). Pass `tracker_dns_preferences`, `dht_read_only`, `dht_bind` and `super_seed` in the session configuration when needed. The first and last are opt-in. A read-only DHT still performs lookups. The [Node adapter](../packages/node/README.md#protocol-settings-by-engine) maps its options to these same settings.

## Rust applications

The [Rust crate](../crates/engine/README.md) exposes the async `Client` and `Torrent` API on the caller's Tokio runtime. A default Cargo build needs no libdatachannel or prior Makefile build. Use `python3 tests/native/rust-package.py` from the repository root to verify the Cargo archive in a standalone consumer. The distribution plan is in [PUBLISHING.md](PUBLISHING.md).

## Build

Use Cargo with Rust 2024 support and a native toolchain for AWS-LC. Run `make -C native` to build the Rust session library with WebRTC. The `rust-native` target copies the same library under the filename used by the Node binding. The Rust WebRTC stack handles ICE, DTLS and SCTP.

The optional Node-API adapter needs Node headers and a C++17 compiler. Run `make -C native node` and see the [Node engine selector](../packages/node/README.md#choosing-an-engine). The [Blood experiment](../experiments/blood/README.md) has its own build and dependencies.

## Embedding Rust from C

Use the matching [session header](../crates/engine/ztorrent.h) and shared library. The former Cargo `direct` feature and single-peer Rust exports have been removed. Recompile C callers after migrating them. The Node and Python session bindings already use this interface.

1. Open a session with `zt_session_open` or `zt_session_open_with_store`.
2. Send [commands](SESSION.md) through `zt_session_call`. Use `inspect` for metainfo, `add` with peers or trackers for downloads, and `seed` for a file or directory. Keep an existing session open to serve verified data. The session owns TCP and WebRTC connections.
3. Free each reply with `zt_buffer_free`, including errors. Cancel pending work with `zt_session_cancel` and wait for callers to return before `zt_session_close`.

The [C example](../bindings/c/example.c) prints session information or passes the binary reply of a magnet lookup to `add`. It closes the session after printing the reply.

## Test and measure

```sh
make -C native check
pnpm exec turbo build --filter=@z-torrent/node --filter=@z-torrent/browser
pnpm --filter @z-torrent/browser exec playwright install --only-shell chromium
make -C native test-session
make -C native test-http
make -C native test-wire
make -C native test-v2
make -C native test-webrtc-session
make -C native test
make -C native bench-memory
```

`check` runs Rust tests and checks the C example. `test` adds [session tests](../tests/native/session.mjs) and [browser transfers](../tests/native/interop.mjs) over WebRTC. The receivers verify payloads, including short final blocks.

See [benchmarks and results](../benchmarks/native/README.md) for TCP comparisons, optional dependencies and mixed-engine runs.
