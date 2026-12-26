# Z-Torrent native engines

Use [ztorrent-rust](https://crates.io/crates/ztorrent-rust) with Tokio, [@z-torrent/native](../bindings/node/loader/README.md) with Node.js or the [shared library and C header](https://github.com/skrylnikov/z-torrent/releases/tag/native-v0.1.2) with a host language. Keep the libraries in the same directory. The binary archives include the Rust engine with WebRTC support. Blood is a separate source-only experiment.

The [Rust session API](SESSION.md) defaults to the [Z-Torrent engine](../crates/engine/src/session/native) for new sessions. It runs multiple v1, [v2 and hybrid](SESSION.md#bittorrent-v2-and-hybrid) torrents over TCP, uTP and opt-in [WebRTC](SESSION.md#browser-peers), discovers peers through DHT and trackers, retrieves magnet metadata, supports [Web Seeds and loopback HTTP playback](SESSION.md#web-seeds-and-http-playback) and streams verified ranges during downloads. See [wire extensions and TCP encryption](SESSION.md#wire-extensions-and-tcp-encryption) and [NAT-PMP](SESSION.md#nat-pmp) for session options. It includes a [Python binding](../bindings/python/session.py). The shared direct API described below supports WebRTC and optimized single-peer transfers.

The native session supports [piece priorities and adaptive read-ahead](SESSION.md#piece-selection-and-read-ahead). Choose [disk, bounded RAM or a host-provided piece store](SESSION.md#piece-stores). See the [streaming tests](../tests/native/streaming.py) for examples using the Python binding.

Each of the two shared libraries embeds a single-peer BitTorrent transfer in a native application. It runs without a JS runtime. The host gives it a torrent, a peer ID, storage and either a TCP address or a WebTorrent tracker URL. [Rust](../crates/engine/src) and [Blood](../experiments/blood) each implement metainfo, handshakes, signaling, block scheduling, verification and serving. Both use [io.cpp](../crates/engine/io.cpp) to adapt POSIX sockets and [libdatachannel](https://github.com/paullouisageneau/libdatachannel/tree/v0.24.2) to blocking reads and writes, including ICE gathering, channel callbacks and backpressure.

[Blood](https://blood-lang.org/) is pre-alpha and labels its cryptography unaudited. The Blood engine uses its SHA-1 and SHA-256 for protocol compatibility. Rust uses RustCrypto. Use trusted test data and isolated peers. The API and binary interface may change.

## Rust applications

The [Rust crate](../crates/engine/README.md) exposes the async `Client` and `Torrent` API on the caller's Tokio runtime. A default Cargo build needs no libdatachannel or prior Makefile build. Use `python3 tests/native/rust-package.py` from the repository root to verify the Cargo archive in a standalone consumer. The distribution plan is in [PUBLISHING.md](PUBLISHING.md).

## Build

For the optional Node-API binding, run `make -C native node` after installing the dependencies below. See the [Node engine selector](../packages/node/README.md#choosing-an-engine) for setup, tests and deployment.

Tested with Rust 1.95, Blood 0.0.20, libdatachannel 0.24.2, Apple Clang and OpenSSL 3 on macOS arm64. The Node packaging matrix tests macOS arm64 and x64, Linux glibc arm64 and x64, and Linux musl x64. There is no Windows socket adapter.

Choose `make -C native rust` with Cargo and a Rust 2024 compiler, `make -C native rust-native` to omit the legacy session engine, `make -C native blood` with Blood, or `make -C native` for both. For the Blood build install [Blood 0.0.20](https://github.com/anomalyco/blood/releases/tag/v0.0.20) on PATH or under `native/.deps/blood`. Build libdatachannel with WebSocket support, CMake, a C++17 compiler and OpenSSL development headers. From the repository root, an example for macOS is

```sh
mkdir -p native/.deps
git clone --branch v0.24.2 --depth 1 --recurse-submodules --shallow-submodules \
  https://github.com/paullouisageneau/libdatachannel.git native/.deps/rtc
cmake -S native/.deps/rtc -B native/.deps/build -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$PWD/native/.deps" -DCMAKE_INSTALL_LIBDIR=lib \
  -DNO_TESTS=ON -DNO_EXAMPLES=ON -DNO_MEDIA=ON -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
  -DOPENSSL_ROOT_DIR="$(brew --prefix openssl@3)" -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0
cmake --build native/.deps/build --parallel --target install
cp native/.deps/rtc/LICENSE native/.deps/libdatachannel-LICENSE
make -C native
```

For an existing build use `make -C native RTC_PREFIX=/path/to/prefix BLOOD=/path/to/blood`. The prefix must contain `include/rtc` and `lib`. Keep the versioned libdatachannel library next to the selected library in `dist/`. Its OpenSSL dependencies must also be available on the target. Build artifacts and tools are ignored by Git. The pnpm workspace builds independently.

## Embedding the direct API

Use one implementation per client. Both expose the same basic `zt_*` interface. Rust also supports reusable seeds. Handles belong to the library that created them.

| Engine | Library in `dist/` | C header in `dist/` | Python test selection |
| --- | --- | --- | --- |
| Rust | `libztorrent_rust.dylib` or `.so` | `ztorrent_rust.h` | `ZT_ENGINE=rust` |
| Blood | `libztorrent.dylib` or `.so` | `ztorrent.h` | `ZT_ENGINE=blood` (default) |

See [the C example](../bindings/c/example.c) (define `ZT_RUST` for Rust) and [the Python ctypes bindings](../tests/native/abi.py). The library never retains a caller's buffers after a call. Pass byte slices as a pointer and a byte count, without a trailing NUL. Keep all input memory valid and immutable during calls. Give each writable buffer exclusive access without aliasing any other argument.

1. Run blocking calls on a worker thread. Rust needs no thread registration. For Blood, call `blood_thread_enter()` once on entry and `blood_thread_leave()` on exit. Check `blood_last_trap_code()` immediately after each export, since a trap can also return zero. Discard the result on a trap.
2. Call `zt_inspect` with the raw torrent and a 20-byte output buffer. It returns the payload length or zero on rejection. The identifier is SHA-1 of the original info dictionary for v1 and hybrid, or the first 20 bytes of SHA-256 for v2. Apply an application size limit before allocating storage.
3. Choose a transport from the table. Use a fresh 20-byte peer ID, consistent between signaling and the wire handshake. A zero handle means connection setup failed. Use only handles returned by this library, on one thread at a time.
4. Call `zt_download` with a writable buffer of exactly the reported length or `zt_seed` with a read-only buffer of that length. A file mapping can back the buffer. Do not access or publish the download until the call succeeds. A failure can leave partially written data. The seed checks all pieces before the handshake and serves until disconnect or error.
5. Call `zt_close` once for every connection and listener after the blocking call returns. Never reuse a closed handle.

| Transport | Entry points |
| --- | --- |
| TCP | `zt_tcp_connect` takes a literal IPv4 address and port. Alternatively use `zt_tcp_listen`, `zt_tcp_port` and `zt_tcp_accept`. Port zero selects a free port. |
| WebTorrent | Use `zt_tracker_connect` if another peer is already announced or `zt_tracker_accept` to announce first and wait for an offer. Pass the tracker URL explicitly and set seed to 1 for upload or 0 for download. Both return a WebRTC connection. |
| App-specific signaling | Create a connection with `zt_rtc_create(1)` for the initiator or `zt_rtc_create(0)` for the responder. Exchange offers and answers through `zt_rtc_local` and `zt_rtc_remote`. Use a 65536-byte SDP buffer. |

Transfer results are 0 for completion, -1 for invalid arguments or metainfo, -2 for I/O failure, -3 for invalid wire data and -4 for failed piece verification. A successful seed return means the peer disconnected cleanly. Only the receiver can confirm it obtained the full payload.

### Reusing a Rust seed

For repeated uploads, the Rust library can keep a private verified snapshot. See `serve_file` in [example.c](../bindings/c/example.c).

1. Call `zt_seed_open` before accepting peers. Supply the metainfo, a trusted local path to a regular file containing the flat payload in torrent order, a maximum payload size in bytes and an output pointer. The library rejects oversized or incorrectly sized inputs with -1. It reads and verifies the entire file once. On error the output is null.
2. Call `zt_seed_serve` for each connected TCP or WebRTC peer. Multiple workers can share the snapshot with a separate connection per worker. Close each connection with `zt_close`. Changes to the file after preparation do not change the snapshot.
3. Call `zt_seed_free` once after all workers return. The snapshot owns one payload-sized allocation plus metainfo until then. Account for other active torrents and per-peer buffers when setting the limit. Use `zt_seed` with a file mapping when memory is tight.

Both Rust paths check seeds of at least 8 MiB using up to four threads including the caller. This can temporarily increase CPU utilization during preparation. The receiver checks every completed piece in either mode.

### Rust download verification

Every Rust download starts by verifying pieces on the receiving thread. For payloads of at least 8 MiB with multiple pieces of at least 16 KiB, the receiver measures time spent verifying pieces relative to elapsed time. It can start up to three workers per download, capped at one fewer than the available logical CPUs. Smaller transfers and single-core hosts verify inline. If a thread cannot start, the receiver keeps its current workers and lowers the cap for that download.

The [controller](../crates/engine/src/adaptive.rs) samples after 2 MiB of verified data or 64 ms, at piece boundaries. It allows 32 ms to observe the initial traffic burst, shortened to 4 ms if verification occupies at least 55% of the interval. The sum of check durations can exceed wall time when workers run concurrently. Growth thresholds are 0.20, 0.65 and 1.30 times the elapsed time. Lower thresholds of 0.10, 0.40 and 0.95 and a 250 ms quiet period prevent frequent changes around a boundary. The receiver drains pending results before resizing. A completely idle socket triggers no new samples until more pieces arrive.

The workers borrow completed pieces from the caller's output buffer. Each queue holds up to 16 references, targeting 2 MiB of pending data per worker with at least one piece per queue. The client sends `HAVE` in order after successful checks and waits for every check before reporting success. All workers finish before the C call returns, including on failure.

## Direct API scope

- One connection per transfer, with separate upload and download roles. The downloader expects a complete source. It pipelines up to 64 requests for 16 KiB blocks, accepts reordered responses and verifies completed pieces. Each `zt_seed` call rechecks the entire input.
- v1 single and multi-file metainfo use a single flat byte range in torrent order. The host owns storage and file layout. Single-file v2 verifies the piece layer against the file root, then checks each piece. Single-file hybrid uses the v1 swarm and verifies both sets of hashes.
- A v1 native seed can supply BEP 9 metadata to a browser or Node peer starting from a magnet. Direct transfers require metainfo. Rust can obtain it through the session `resolve` command. The direct API lacks v2 hash exchange and multi-file v2/hybrid support.
- WebRTC uses an ordered data channel with local ICE candidates. The direct tracker exchange is one-shot. Use the Rust session API for STUN/TURN configuration, periodic announces and reconnects. The local tests do not establish connectivity through NAT. Signaling waits up to 15 seconds per read, and connected transfers use 30-second I/O timeouts. There is no asynchronous cancellation API.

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

`check` runs the Rust controller tests, compiles the C example for syntax and exercises both libraries from Python 3, including corrupt data, truncated messages, reordered blocks and a modified v2 layer. It sets the library search path for the Cargo test binary to include `native/dist`. `test` adds [15 transfers](../tests/native/interop.mjs) per library against the workspace clients, with local TCP or an actual Chromium data channel and WebSocket tracker. The Python process calls the shared library. JS runs the independent peer and test infrastructure. The receiver checks the full random payload including a short final block.

See [benchmarks and results](../benchmarks/native/README.md) for the six-engine TCP comparison, optional dependencies, mixed-engine runs, and the separate in-memory TCP and WebRTC tests.
