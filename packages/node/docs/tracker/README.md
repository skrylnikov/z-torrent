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

## CLI

The package exposes the `bittorrent-tracker` binary (see `package.json` `bin`).

```bash
npx bittorrent-tracker --help
```

## License

MIT. See [LICENSE](./LICENSE).
