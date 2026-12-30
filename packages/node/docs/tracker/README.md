# @z-torrent/node/tracker

BitTorrent tracker **client** and **server** for Node.js and the browser: HTTP(S), UDP ([BEP 15](https://www.bittorrent.org/beps/bep_0015.html)), and WebSocket / WebRTC-style signaling.

The HTTP server returns the observed address in the packed [BEP 24](https://www.bittorrent.org/beps/bep_0024.html) `external ip` field. The Node HTTP client exposes this as `externalIp` on the `update` event. Treat this value as a tracker observation.

The HTTP client honors [BEP 31](https://www.bittorrent.org/beps/bep_0031.html) `retry in` on failed announce and scrape requests. The delay is in minutes. `never` applies for the life of the tracker instance. Scrape restrictions are tracked separately for each query.

## Install

```bash
npm install @z-torrent/node
```

Requires **Node.js ≥ 24**.

### SOCKS5 for UDP trackers

Install `socks@^2.8.7` for UDP announce and scrape requests through a SOCKS5 relay.
Pass the following option to the tracker `Client`, or under `tracker` on `ZTorrent`.

```js
const proxyOpts = {
  socksProxy: { proxy: { type: 5, host: '127.0.0.1', port: 1080 } },
}
```

If the module is missing, the tracker emits `trackerError` and `warning` and skips
the request. Direct UDP trackers work without the module. This setting does not
route peer connections or DHT traffic through the proxy.

### DNS tracker preferences

Both Node.js engines support [BEP 34](https://www.bittorrent.org/beps/bep_0034.html) for direct HTTP, HTTPS and UDP trackers. DNS preferences are off by default because TXT records can change where announces and scrapes go.

```js
import { ZTorrent } from '@z-torrent/node'

const client = new ZTorrent({ tracker: { dnsPreferences: true } })
```

Use `createClient({ engine: 'rust', tracker: { dnsPreferences: true } })` for the Rust engine. The equivalent native session option is `tracker_dns_preferences`. Rust tracker scrapes only use HTTP(S).

For the standalone tracker `Client` or `Client.scrape()`, pass `dnsPreferences: true` directly. Only use this for public trackers. ZTorrent skips TXT lookups for known private torrents. A magnet may start discovery before the privacy flag is available. Proxy configurations, WebSockets and IP literals bypass TXT lookups.

The client checks TXT records at tracker startup. It keeps a listed endpoint. If the endpoint is missing, it tries the first compatible entry on the same host. For example, `BITTORRENT UDP:1337 TCP:8080` changes `http://tracker.example/announce` to `udp://tracker.example:1337/announce`. A bare `BITTORRENT` or `BITTORRENT DENY ALL` disables the host. If no endpoint remains, the client reports a tracker error so a different tier can take over.

HTTPS stays on HTTPS. Only URLs with the root or `/announce` path and no credentials, query or fragment can be rewritten. An unlisted URL outside these rules is skipped. Missing records, DNS errors, a two-second timeout or a full lookup pool (32 distinct hosts) leave the original URL unchanged.

### Large seed libraries

The JS engine automatically groups complete public seeds when WebRTC is available and the tracker list contains exactly the root WebSocket and HTTP announce URLs for the same host. For example, pass the following list to `client.seed()` or embed it in the torrent.

```js
const announce = ['wss://tracker.z-torrent.xyz', 'https://tracker.z-torrent.xyz/announce']
client.seed(path, { announce })
```

The tracker must advertise `X-ZTorrent-Session: 1`. One socket per peer identity and listening configuration registers up to 2,048 hashes per frame and refreshes the session with a single ping. After a disconnect, the client registers the remaining seeds again. An unsupported tracker uses ordinary announces. A rejected registration falls back individually. Private, partial and hybrid torrents, proxy connections and lists with extra trackers keep ordinary discovery. Set `tracker: { library: false }` to opt out.

A `peerDemand` event on the torrent carries a public reader address. By default the seed can dial the reader within the peer budget and blocklist rules. Set `seedOutgoingConnections: false` to skip this dial. The standalone tracker `Client` requires `library: true`, a common peer ID and port, and `start({ left: 0 })`. It emits `demand` for the caller to handle. A batch registration `update` confirms the hash and tracker URL. Use `scrape()` for swarm counts.

To check availability explicitly, supply up to 256 **public** v1 or v2 hashes. This sends the requested hashes to the tracker. Counts describe registrations and do not guarantee that a peer is reachable.

```js
import { getAvailability } from '@z-torrent/node/tracker'

const counts = await getAvailability('https://tracker.z-torrent.xyz', [infoHash])
const { seeds, webrtc } = counts[infoHash]
```

## API

Use named imports from the tracker entry point.

```js
import { Client, Server } from '@z-torrent/node/tracker'
```

### Subpath exports

| Path                             | Purpose                                                   |
| -------------------------------- | --------------------------------------------------------- |
| `@z-torrent/node/tracker`        | `Client` and `Server`                                     |
| `@z-torrent/node/tracker/client` | Node tracker client with HTTP, UDP and WebSocket support. |
| `@z-torrent/node/tracker/server` | Tracker server only                                       |
| `@z-torrent/browser/tracker`     | WebSocket-only client for browsers                        |

### Client (Node)

```js
import { Client } from '@z-torrent/node/tracker'

const client = new Client({
  infoHash: '0123456789012345678901234567890123456789', // 40-char v1 info hash hex (or Uint8Array)
  peerId: Buffer.from('01234567890123456789'), // 20 bytes
  announce: ['http://tracker.example/announce'],
  port: 6881,
})

client.on('error', (err) => {
  console.error(err)
})
client.on('warning', (err) => {
  console.warn(err)
})

client.start()

client.on('update', (data) => {
  console.log(data.announce, data.complete, data.incomplete)
})

client.stop()
client.destroy()
```

For **WebSocket / WebRTC** trackers in Node, pass a WebRTC implementation (for example [`wrtc`](https://www.npmjs.com/package/wrtc)):

```js
import wrtc from 'wrtc'

const client = new Client({
  infoHash,
  peerId,
  announce: ['ws://tracker.example'],
  port: 6881,
  wrtc,
})
```

### Client (browser)

Import the browser client entry so the bundle does not pull in Node-only UDP/HTTP stack:

```js
import { Client } from '@z-torrent/browser/tracker'

const client = new Client({
  infoHash,
  peerId,
  announce: ['wss://tracker.example'],
  rtcConfig: { iceServers: [] },
})
```

### Server

```js
import { Server } from '@z-torrent/node/tracker'

const server = new Server({
  http: true,
  udp: true,
  ws: true,
  stats: true,
})

server.on('error', (err) => console.error(err))
server.on('warning', (err) => console.warn(err))

server.listen(8000, () => {
  console.log('listening')
})
```

### Scrape

```js
import { Client } from '@z-torrent/node/tracker'

Client.scrape({ announce, infoHash: [hash1, hash2] }, (err, results) => {
  // ...
})
```

### Partial seeds and counters

The Node tracker server supports BEP 21. A peer with data left and `event=paused` counts as incomplete and is excluded from `downloaders`. On trackers returning both fields, `incomplete - downloaders` gives the partial seed count. A missing `downloaders` field means the count is unknown. HTTP(S) and WebSocket clients repeat the event while the selection is complete. UDP announces use a regular update.

The native client exposes `await client.trackerScrape(announce, hashes)` for HTTP(S). It accepts 1–64 hex swarm IDs and returns counters keyed by hash. [DHT scrapes](../dht/README.md#dht-scrapes) use estimates from the public DHT.

UDP announces include the path and query in BEP 41 URLData. The Node tracker server exposes them to its filter as `params.urlData`. Use HTTPS for tracker credentials.

## CLI

The package exposes the `bittorrent-tracker` binary (see `package.json` `bin`).

```bash
npx bittorrent-tracker --help
```

## License

MIT. See [LICENSE](../../LICENSE).
