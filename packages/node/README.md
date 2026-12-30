# @z-torrent/node

Node.js entry for [Z-Torrent](https://github.com/skrylnikov/z-torrent): streaming BitTorrent client built on [`@z-torrent/core`](https://www.npmjs.com/package/@z-torrent/core) with TCP/µTP, DHT, trackers, LSD, and optional WebRTC (via `@thaunknown/simple-peer`).

## Install

[Run a JS ↔ Rust transfer](docs/get-started.md) · [API](docs/api.md) · [BEP matrix](docs/bep_support.md) · [Documentation](docs/README.md) · [FAQ](docs/faq.md)

```bash
npm install @z-torrent/node
```

### µTP for the JavaScript engine

The default installation uses TCP for direct peer connections. To keep µTP support
when upgrading, install the optional native binding alongside the client.

```sh
npm install @z-torrent/node utp-native@^2.5.3
```

With the binding available, µTP is enabled by default. Set `utp: false` for TCP only.
Without the binding, `ZTorrent.UTP_SUPPORT` is `false` and explicitly setting `utp: true`
emits a `warning` event. The Rust engine handles µTP independently.

With µTP and PEX enabled, public torrents support [BEP 55](https://www.bittorrent.org/beps/bep_0055.html)
over IPv4. After TCP and µTP both fail, the client can ask a connected peer that advertised
the destination via PEX to coordinate simultaneous µTP connections. The intermediary
exchanges public peer addresses only. It does not forward torrent data.

### WebRTC for the JavaScript engine

To connect to browser peers via WebSocket trackers, install the optional WebRTC peer
when upgrading or installing the client.

```sh
npm install @z-torrent/node @thaunknown/simple-peer@^10.1.0
```

`@thaunknown/simple-peer` brings in `webrtc-polyfill` and its native binding.
Without it, `ZTorrent.WEBRTC_SUPPORT` is `false`. TCP, optional µTP, DHT, and HTTP and UDP
trackers still work. The tracker client skips WebSocket URLs and emits a warning for each.

### Automatic port mapping

The JavaScript engine uses the optional peer `@silentbot1/nat-api` for UPnP and NAT-PMP.
To keep automatic port mapping when upgrading, install both packages together.

```sh
npm install @z-torrent/node @silentbot1/nat-api@^0.4.9
```

With the peer installed, both protocols default to enabled. Set `natUpnp: false` or
`natPmp: false` independently. Setting both to `false` skips loading the peer.
Without the peer the client runs without port mapping. Explicitly enabling a protocol
in that case emits a `warning` event.

### IPv6 trackers

The JavaScript engine supports [BEP 7](https://www.bittorrent.org/beps/bep_0007.html) and IPv6 UDP trackers. With a dual-stack listener, direct HTTP(S) and UDP announces use one address per available family, sharing a random key for the torrent. The OS selects the source within each family. Set `tcpHost` to a specific local IP to restrict the source, or `localAddress` when using the standalone tracker client. Configured proxies handle destination selection. The Node native adapter defaults to IPv4. Set `tcpHost: '::'` for dual stack.

The tracker server accepts IPv6 literals such as `server.listen(6969, '::1')`. For separate UDP bind addresses pass `{ udp: '127.0.0.1', udp6: '::1' }` as the second argument.

### SOCKS5 for UDP trackers

If you use `tracker.proxyOpts.socksProxy` for UDP trackers, install the optional peer
when upgrading or installing the JavaScript client.

```sh
npm install @z-torrent/node socks@^2.8.7
```

Without this package, a configured SOCKS5 request fails without sending a direct UDP
request. See the [tracker configuration](docs/tracker/README.md#socks5-for-udp-trackers).

### Rust engine

For the prebuilt Rust engine on Node.js 24.11 or newer, keep optional dependencies enabled.

```sh
npm install @z-torrent/node @z-torrent/native
```

Use [the engine selector](#choosing-an-engine) to switch at runtime. If installation scripts are disabled, import `@z-torrent/node/native` directly. The main entry can load JS WebRTC dependencies that require an install script.

## Usage

Use the **named** export `ZTorrent` (there is no default export).

```js
import { ZTorrent } from '@z-torrent/node'

const client = new ZTorrent({
  dht: true,
  tracker: true,
  lsd: true,
})

client.on('error', (err) => {
  console.error(err)
})

const torrent = client.add('magnet:?xt=urn:btih:…')

torrent.on('ready', () => {
  console.log('Torrent metadata ready', torrent.name)
})

torrent.once('done', () => {
  console.log('Download complete')
  client.destroy()
})
```

Static fields on the class:

- `ZTorrent.VERSION` — package version string
- `ZTorrent.WEBRTC_SUPPORT` — whether WebRTC data channels are available
- `ZTorrent.UTP_SUPPORT` — whether µTP listener support is available (native `utp-native`)

## Initial seeding

For [BEP 16](https://www.bittorrent.org/beps/bep_0016.html) initial seeding, pass `{ superSeed: true }` to JavaScript `client.seed()` or `client.add()`. For Rust, set `native: { super_seed: true }` on the client. Check `torrent.superSeed` on either engine. The mode requires uploads and a complete copy at startup. Each downloader gets one piece at a time. The seed waits for another peer to report that piece before offering the next. Leave this off for a single recipient or peers that cannot connect to each other.

## Adaptive peer connections

[Canonical peer priority (BEP 40)](https://www.bittorrent.org/beps/bep_0040.html) uses the public
listener address or the external IP reported by an HTTP tracker for that torrent. It orders
queued peers within 250 ms batches and breaks ties when reducing connections. At the torrent
limit, a higher-priority incoming peer can replace an idle peer with no outstanding requests.
Without a public address for the matching IP family, peers keep a neutral priority.

With µTP enabled, the JS engine starts with TCP for a new IPv4 peer. If the BitTorrent handshake is still pending after 250 ms, it also tries µTP. An error starts the alternate immediately. The first valid handshake wins one peer slot.

Torrents on the same client share up to 1,024 recent peer addresses for ten minutes. Handshake times, failures and download rates determine which transport starts first and its 100–250 ms head start. After two slow or stalled three-second samples with outstanding requests, the client can probe the other transport once per minute. It keeps the original connection if data arrives during the probe. A configured download cap disables these probes.

WebRTC peers use separate tracker signaling. IPv6 and clients without µTP support use TCP for direct connections.

## Choosing an engine

Use `createClient` to choose between the JS and Rust engines. The default is JS. Existing `new ZTorrent(options)` calls continue using JS and do not load the native addon. The browser package stays on JS.

```ts
import { createClient } from '@z-torrent/node'

const engine = process.env.ZTORRENT_ENGINE === 'rust' ? 'rust' : 'js'
const path = '/absolute/path/to/downloads'
const client = createClient({ engine, native: { root: path } })
client.on('error', console.error)
const torrent = client.add(process.argv[2], { path })
torrent.once('ready', () => console.log(torrent.name, torrent.files.length))
torrent.once('done', () => console.log('Seeding', torrent.magnetURI))
// At application shutdown, call client.destroy(callback).
```

With a runtime engine value, TypeScript exposes the shared `TorrentClient`, `ClientTorrent` and `ClientFile` interfaces. A literal engine selects its concrete client type. Both clients support `add`, `seed`, `get`, `remove`, events, transfer statistics, IP peer changes, pause/resume, piece priorities, inclusive file ranges, async iteration and Web Streams.

For Rust-only processes, import the native entry point to skip loading the JavaScript engine and its networking dependencies. It defaults to Rust and uses the same native classes as the main entry point.

```ts
import { createClient } from '@z-torrent/node/native'

const client = createClient({ native: { root: '/absolute/path/to/downloads' } })
```

### Prebuilt Rust packages

Install `@z-torrent/native` next to `@z-torrent/node` in the same application. Keep optional dependencies enabled so the package manager can select the platform binary. JS-only applications do not need the loader. See the [packaging tests and platform list](../../native/PUBLISHING.md).

### Building Rust locally

From the repository root, install the [native prerequisites](../../native/README.md#build) and build the workspace dependencies. The addon needs the Node C headers. Override `NODE_INCLUDE` if they are outside the Node installation prefix.

```sh
pnpm exec turbo build --filter=@z-torrent/node
make -C native node
make -C native test-node
```

Rust selection resolves `native.addonPath`, then `ZTORRENT_NODE_ADDON`, then a local workspace build when running from this repository, then `@z-torrent/native`. Use trusted absolute paths for manual overrides and distribute the matching shared libraries alongside the addon. A missing or incompatible binary raises an error when Rust is selected.

### Protocol settings by engine

| Task                                                                         | JavaScript                           | Rust through Node.js                                 |
| ---------------------------------------------------------------------------- | ------------------------------------ | ---------------------------------------------------- |
| [BEP 34 tracker preferences](docs/tracker/README.md#dns-tracker-preferences) | `tracker: { dnsPreferences: true }`  | `tracker: { dnsPreferences: true }`                  |
| [Read-only DHT](docs/dht/README.md)                                          | `dht: { readOnly: true }`            | `native: { dht_read_only: true }`                    |
| Bind DHT to local IPs                                                        | `dht: { bindAddress: ip }`           | `native: { dht_bind: [ip1, ip2] }`                   |
| µTP fast start                                                               | Unavailable                          | `utp: true, native: { utp_fast_start: true }`        |
| µTP hybrid sender (experimental)                                             | Unavailable                          | `utp: true, native: { utp_hybrid: true }`            |
| Initial super-seeding                                                        | `superSeed: true` on add or seed     | `native: { super_seed: true }` on the client         |
| [Tracker scrape](docs/tracker/README.md)                                     | Standalone tracker `Client.scrape()` | `client.trackerScrape(announce, hashes)` for HTTP(S) |
| [DHT scrape](docs/dht/README.md#dht-scrapes)                                 | `client.dhtScrape(hash)`             | `client.dhtScrape(hash)`                             |

Use a concrete engine type for `torrent.partialSeed` and `torrent.invalidatePiece(index)`. The shared TypeScript interface for a runtime-selected engine exposes a smaller set of methods. The Rust adapter accepts only `dnsPreferences` in a tracker options object. Other JS tracker settings such as proxy agents are unsupported.

### DHT sampling in both engines

Use `await client.dhtSample(addr, target)` to request a [BEP 51](https://www.bittorrent.org/beps/bep_0051.html) sample from one DHT node. Pass a numeric IP and port in `addr`. The optional 40-digit hex target selects nearby contacts. A reply includes `samples` (hex strings), `num`, `interval` (seconds), `id` and `nodes`. Wait at least `interval` seconds before asking that address again. A timeout or unsupported query returns `null`.

### Distributed feeds in both engines

Publish a [BEP 49](https://www.bittorrent.org/beps/bep_0049.html) feed with
`client.seed(dir, { announce: [], feed: { items: ['a.torrent', 'b.torrent'] } })`.
Rust requires a directory under `native.root`. After the seed event, `torrent.feed.items`
lists the file indices. Use `client.add(await torrent.feedItem(index))` to queue a
chosen torrent. See the [feed API](docs/api.md#distributed-torrent-feeds).

### Native behavior

- Use one `native.root` per download directory. An explicit `add` path must match it. Without a root, Rust uses a private temporary directory and deletes its contents on client shutdown. For persistence configure both `native.root` and a separate `native.state_dir`. Use `overwrite: true` on native add to verify and reuse existing files.
- Native add accepts metainfo bytes, a torrent file path, a v1 hex ID or a magnet. For a magnet with discovery disabled, supply `peers` on native add or call `addPeer` in the `infoHash` listener. Once resolution starts, new addresses are applied after metadata arrives. Peer controls accept IP endpoints and localhost.
- Native seed accepts a buffer, a file or a directory under the root. Buffers and external files are staged in a unique directory under the root. With an explicit root these copies remain there. Directories must already be under the root. File-path seeding requires disk storage. JS chunk store constructors and private torrent creation are unsupported by the native adapter.
- Use `native.ram_bytes` for bounded in-memory downloads. To enable HTTP playback set `native.http_listen` to `127.0.0.1:0`. WebRTC is opt-in via `native.webrtc`. Native `secure: true` selects preferred TCP encryption with plaintext fallback. Use `native.tcp_encryption: 'required'` for mandatory TCP encryption.
- Native control methods enqueue changes. Rust signals state changes through Node-API. Traffic updates are batched over 100 ms, with a final refresh when speed samples expire. Call `destroy()` to release the subscription and session. Subscribe to `nativeEvent` for the underlying session events. JS-specific wire objects, plugins and server construction remain on the JS engine.
- For direct access, await the native client's `ready` event and use `client.session.call({ op: 'info' })`. For independent management use `await NativeSession.open({ root })`, `session.call(command, payload, timeoutMs)` and `await session.close()`. See the [session API](../../native/SESSION.md). Blocking ABI calls use the Node worker pool. Avoid filling it with concurrent long waits.

## Local performance

With the published 0.2.0 Node client and 0.1.0 Rust engine, a 512 MiB TCP loopback transfer on Apple M3 Pro reached a median 3,261 MiB/s through the native entry and 886 MiB/s through JavaScript. The test used seven measured rounds with one seed and one receiver. On a Linux VM with a 2 GiB file and high I/O pressure, JS led at 502 MiB/s versus 160 MiB/s with Rust across three rounds. Moving both files to tmpfs on that VM gave 1,586 MiB/s with Rust and 564 MiB/s with JS across seven rounds. See [all measurements and limits](https://github.com/skrylnikov/z-torrent/tree/main/benchmarks/native#release-comparison) before extrapolating to other workloads.

## Scripts (package development)

```bash
pnpm run build      # tsdown → dist/
pnpm run typecheck  # tsc --noEmit (src only)
pnpm test           # fast suite (skips flaky localhost tracker/DHT integration)
pnpm run test-live  # sets Z_TORRENT_LIVE=1; needs working local UDP/TCP sockets
```

## License

[MIT](LICENSE). Z-Torrent is maintained by Dmitriy Skrylnikov. The original WebTorrent notices are included.
