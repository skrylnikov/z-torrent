# Blood experiment

For the Blood build install [Blood 0.0.20](https://github.com/anomalyco/blood/releases/tag/v0.0.20) on PATH or under `native/.deps/blood`. Build libdatachannel with WebSocket support, CMake, a C++17 compiler and OpenSSL development headers. From the repository root, an example for macOS is

```sh
mkdir -p native/.deps
git clone --branch v0.24.2 --depth 1 --recurse-submodules --shallow-submodules \
  https://github.com/paullouisageneau/libdatachannel.git native/.deps/rtc
cmake -S native/.deps/rtc -B native/.deps/build -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$PWD/native/.deps" -DCMAKE_INSTALL_LIBDIR=lib \
  -DNO_TESTS=ON -DNO_EXAMPLES=ON -DNO_MEDIA=ON -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
  -DOPENSSL_ROOT_DIR="$(brew --prefix openssl@3)" -DCMAKE_OSX_DEPLOYMENT_TARGET=15.0
cmake --build native/.deps/build --parallel --target install
make -C native blood
```

For an existing build use `make -C native blood RTC_PREFIX=/path/to/prefix BLOOD=/path/to/blood`. The prefix must contain `include/rtc` and `lib`. Keep the versioned libdatachannel library next to the selected library in `dist/`. Its OpenSSL dependencies must also be available on the target. Build artifacts and tools are ignored by Git. The pnpm workspace builds independently.

The experiment exports a separate single-peer ABI in `native/dist/ztorrent.h`. See [the ctypes test host](../../tests/native/abi.py). Run `make -C native test-blood` to test TCP and WebRTC with local peers.

1. Run blocking calls on a worker thread. Call `blood_thread_enter()` once on entry and `blood_thread_leave()` on exit. Check `blood_last_trap_code()` immediately after each export, since a trap can also return zero. Discard the result on a trap.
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

## Direct API scope

- One connection per transfer, with separate upload and download roles. The downloader expects a complete source. It pipelines up to 64 requests for 16 KiB blocks, accepts reordered responses and verifies completed pieces. Each `zt_seed` call rechecks the entire input.
- v1 single and multi-file metainfo use a single flat byte range in torrent order. The host owns storage and file layout. Single-file v2 verifies the piece layer against the file root, then checks each piece. Single-file hybrid uses the v1 swarm and verifies both sets of hashes.
- A v1 native seed can supply BEP 9 metadata to a browser or Node peer starting from a magnet. Direct transfers require metainfo. Rust can obtain it through the session `resolve` command. The direct API lacks v2 hash exchange and multi-file v2/hybrid support.
- WebRTC uses an ordered data channel with local ICE candidates. The direct tracker exchange is one-shot. Use the Rust session API for STUN/TURN configuration, periodic announces and reconnects. The local tests do not establish connectivity through NAT. Signaling waits up to 15 seconds per read, and connected transfers use 30-second I/O timeouts. There is no asynchronous cancellation API.
