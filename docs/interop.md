# BitTorrent interoperability

The [Node tests](../packages/node/test/interop/transfer.test.ts) transfer data over TCP
on localhost. Each download starts with empty storage. The tests compare the downloaded
bytes with the original fixture. They use explicit peer addresses and disable trackers,
DHT, local discovery, NAT mapping, web seeds, and uTP.
Two libtorrent cases require protocol encryption at the reference peer.

## Protocol regression tests

The [BEP matrix](../packages/node/docs/bep_support.md) describes implementation scope. To check selection, withdrawal and tracker preferences without public peers, build the packages and run the following from the repository root. The tests need loopback sockets.

```sh
pnpm exec turbo build --filter=@z-torrent/node
pnpm --dir packages/core exec vitest run test/client.test.ts test/protocol/request-index.test.ts
pnpm --dir packages/node exec vitest run test/node/client-deselect.test.ts test/tracker/announce-compat.test.ts test/tracker/dns-preferences.test.ts
cargo test --locked --manifest-path crates/engine/Cargo.toml native::announce
```

The Node tests cover BEP 21 and 54 with two local clients and test TXT policy with controlled resolver responses. The Rust test uses a loopback DNS server and a TCP tracker to verify UDP-to-HTTP repair and attribution to the original URL. For bidirectional Node JS and native transfers, run `make -C native test-node` after installing the [native prerequisites](../native/README.md#build).

## Running the tests

After `pnpm install --frozen-lockfile`, use Python 3.13 for the libtorrent bindings.
From the repository root on macOS or Linux, run the following once.

```sh
python3.13 -m venv node_modules/.interop-venv
node_modules/.interop-venv/bin/python -m pip install --only-binary=:all: -r packages/node/test/interop/requirements.txt
```

Run `pnpm run test:interop` after each change. This builds the Node client and its
dependencies and runs Vitest directly, so a cached test result cannot hide a change
in the Python environment. Set `INTEROP_PYTHON` to an absolute interpreter path to
use a different environment. The default lookup tries the local environment above,
then `python3` on PATH. Missing bindings fail the full run.

| Reference                    | What gets checked                                                                                                                                                    | When                                   |
| ---------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------- |
| µTorrent 3.3                 | Recreate the v1 info dictionary of the bundled Leaves of Grass fixture, including the complete piece list                                                            | Normal and interop suites              |
| WebTorrent 3.0.21            | Both directions, v1 magnets including metadata spanning three BEP 9 messages, multi-file torrents with a shared piece, Unicode paths and a short final block         | Normal and interop suites              |
| libtorrent 2.1.3             | Both directions, v1 magnet with and without PE/MSE, single- and multi-file v2 and hybrid torrents, btmh magnets, hybrid dual-hash magnets and 513-piece v2 transfers | Interop suite, including CI on Node 26 |
| libtorrent metadata fixtures | Preserve the binary piece-layer dictionary byte for byte, check file names and reject a corrupted layer                                                              | Normal parser suite                    |

The µTorrent comparison uses a recorded file. The other two clients run during the
test. The libtorrent scenarios cover both a hybrid torrent's v1 swarm and its
truncated v2 ID. The 513-piece fixture requires more than one hash request.

## Browser WebRTC

Run these commands from the repository root.

```sh
pnpm run test:webrtc:install
pnpm run test:webrtc
```

The [browser tests](../packages/browser/test/webrtc.test.ts) open two isolated
Playwright contexts and a loopback WebSocket tracker. Only the seeder gets the
random 262,161-byte file and metainfo. The downloader receives its magnet link.
Each test counts bytes received over the native RTCDataChannel, checks the wire type
and compares the SHA-256 digest and length of the download with the original.

| Browsers                                              | Clients and magnets                                         | Tests |
| ----------------------------------------------------- | ----------------------------------------------------------- | ----: |
| Chromium, Firefox and WebKit, each paired with itself | Standalone ESM and Vite builds, each with v1, v2 and hybrid |    18 |
| Same browser pairs                                    | Z-Torrent and WebTorrent, v1 in both directions             |     6 |
| Chromium ↔ Firefox and Chromium ↔ WebKit              | Standalone ESM, v1, v2 and hybrid in both directions        |    12 |
| Firefox ↔ WebKit (experimental)                       | Standalone ESM, v1, v2 and hybrid in both directions        |     6 |

CI runs 22 Chromium and Firefox tests on Linux and 14 WebKit tests on macOS,
all with Node 26. The temporary Linux browsers use IP candidates to avoid relying
on multicast DNS. The last six tests run on macOS in a separate
non-blocking step. On a Mac with a VPN, Firefox and WebKit exchanged offers and
answers but ICE did not establish a connection. A direct RTCDataChannel test
without Z-Torrent or a tracker reproduced the failure. Run that pair separately with
`pnpm run test:webrtc:firefox-webkit`.

To narrow the main suite, filter by sender and receiver. Set `ZT_CHROMIUM_CHANNEL`
to use an installed Chromium-based browser in a temporary profile.

```sh
pnpm run test:webrtc -t 'chromium → firefox'
ZT_CHROMIUM_CHANNEL=chrome-canary pnpm run test:webrtc -t 'chromium → chromium'
```

Web seeds are disabled. All cases use a minimal IPv4 STUN responder bound to
127.0.0.1 to help peers discover a loopback candidate. WebTorrent uses an
in-memory chunk store to avoid depending on filesystem access in private contexts.
The suite does not cover public trackers, NAT traversal, TURN, Safari or iOS.

## Compatibility notes

- For a private magnet, pass `{ private: true }` to `add` before discovery starts.
  A bare info hash does not reveal the private flag. Once metadata indicates
  a private torrent, the client retires public discovery and its peers. An explicit
  `private: false` keeps the existing public override.
- A hybrid magnet containing only `btih` can use a legacy peer. It stays in
  the v1 swarm and verifies SHA-1 pieces. Include `btmh` to obtain and verify v2
  layers as well. A full v2 or hybrid torrent requires complete piece layers.
- `secure: true` applies to a single client. It attempts PE/MSE on the first
  outbound TCP connection and permits plaintext fallback. The default is off.
- Tracker byte counters use JavaScript numbers. Integers through
  `Number.MAX_SAFE_INTEGER` are represented exactly.
- The uTP server shares its listening port with outbound peers. During shutdown
  it can continue draining native connections in the background after a one-second
  wait for FIN acknowledgements.

## Regression coverage from the December 2026 review

The March 9 import corresponds to WebTorrent 2.8.5. The [99 subsequent commits](https://github.com/webtorrent/webtorrent/compare/02bfbc529af17371894af77eecb205e781552fe4...dd9f8ae030e392ee6dcd79b6f53b38d8622a647d)
include the move to 3.x. The regular suite covers the following changes alongside
the transfer matrix.

| Area             | Behavior                                                                                                                               | Reference                                                                                                                                                                                                                                                                                                                                                                           |
| ---------------- | -------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Private torrents | Suppress default trackers, LSD, DHT and PEX. Preserve announce tiers and retire old peers when switching trackers.                     | [BEP 27](https://www.bittorrent.org/beps/bep_0027.html), [BEP 12](https://www.bittorrent.org/beps/bep_0012.html)                                                                                                                                                                                                                                                                    |
| Connections      | Count pending dials against `maxConns` and check the outgoing uTP port.                                                                | [WebTorrent #3019](https://github.com/webtorrent/webtorrent/pull/3019), [#3068](https://github.com/webtorrent/webtorrent/pull/3068)                                                                                                                                                                                                                                                 |
| Streaming        | Escape reserved characters in URLs, handle directory web seeds, HEAD, `bytes=0-0` and unsatisfiable ranges.                            | [WebTorrent #3064](https://github.com/webtorrent/webtorrent/pull/3064), [#3067](https://github.com/webtorrent/webtorrent/pull/3067), [#3137](https://github.com/webtorrent/webtorrent/pull/3137), [#3138](https://github.com/webtorrent/webtorrent/pull/3138), [#3139](https://github.com/webtorrent/webtorrent/pull/3139), [BEP 19](https://www.bittorrent.org/beps/bep_0019.html) |
| v2               | Separate BEP 9 metadata from full metainfo. Exchange piece layers, serve leaf proofs and check hybrid file order, offsets and padding. | [BEP 9](https://www.bittorrent.org/beps/bep_0009.html), [BEP 52](https://www.bittorrent.org/beps/bep_0052.html)                                                                                                                                                                                                                                                                     |
| Trackers         | Check UDP counters across 2 and 4 GiB, nonzero IPs and non-compact HTTP peer lists.                                                    | [BEP 15](https://www.bittorrent.org/beps/bep_0015.html), [BEP 23](https://www.bittorrent.org/beps/bep_0023.html), [tracker #599](https://github.com/webtorrent/bittorrent-tracker/pull/599), [#603](https://github.com/webtorrent/bittorrent-tracker/pull/603)                                                                                                                      |
| Fast             | Reject a cancelled outstanding request once, even if a store read finishes later.                                                      | [BEP 6](https://www.bittorrent.org/beps/bep_0006.html)                                                                                                                                                                                                                                                                                                                              |
| PE/MSE           | Check per-client settings and both transfer directions with libtorrent.                                                                | [WebTorrent #3047](https://github.com/webtorrent/webtorrent/pull/3047), [protocol #186](https://github.com/webtorrent/bittorrent-protocol/pull/186), [#189](https://github.com/webtorrent/bittorrent-protocol/pull/189)                                                                                                                                                             |
