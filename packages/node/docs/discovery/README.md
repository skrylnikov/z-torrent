# @z-torrent/node/discovery

Combines DHT, tracker, and LSD (Local Service Discovery) clients behind one API for finding BitTorrent peers (including WebRTC-capable swarms). Used by [Z-Torrent](https://z-torrent.xyz).

## Install

```bash
npm install @z-torrent/node
```

## Usage

```js
import { Discovery } from '@z-torrent/node/discovery'
import { randomBytes } from 'node:crypto'

const discovery = new Discovery({
  infoHash: randomBytes(20), // or 40-char hex string
  peerId: randomBytes(20),
  port: 6881,
  announce: ['udp://tracker.example.com:80'],
})

discovery.on('peer', (peer, source) => {
  // source is 'tracker', 'dht', or 'lsd'
})

discovery.on('dhtAnnounce', () => {
  // DHT announce round finished
})

await new Promise((resolve) => discovery.destroy(resolve))
```

## Constructor options

Required:

- `infoHash` — hex string or `Uint8Array` (20 bytes)
- `peerId` — hex string or `Uint8Array` (20 bytes)
- `port` — client listening port (required in Node.js; omitted when `process.browser` is set)

Optional:

- `infoHashV2Truncated` — first 20 bytes of a hybrid torrent’s SHA-256 hash, as bytes or 40 hex digits. Enables a second tracker and DHT lookup.
- `announce` — tracker URLs (as in a magnet link)
- `intervalMs` — announce interval (default 15 minutes)
- `tracker` — `false`, `true`, or tracker client options object
- `dht` — `false`, `true`, DHT options object, or an existing `DHT` instance
- `dhtPort` — listen port for a DHT instance created by this module
- `lsd` — `false` or `true` (default on when the LSD package is available)
- `userAgent` — HTTP user-agent for tracker requests

The module schedules periodic announces to the DHT and trackers automatically. For a public tracker use `tracker: { dnsPreferences: true }` to opt into [BEP 34](../tracker/README.md#dns-tracker-preferences).

The standalone constructor receives a hash and URLs. It cannot infer torrent privacy. For private torrents prefer `client.add()`, which limits discovery to the torrent's tracker list, suppresses DHT, LSD and PEX, and handles failover. If managing discovery manually, disable DHT, LSD and DNS preferences yourself.

## Methods

### `updatePort(port)`

When the client port changes, re-announce to the DHT and recreate the tracker client.

### `complete(opts?)`

Send the tracker completion event for a full download. A change to seed status can also trigger a DHT announcement. For a partial seed continue ordinary announces with the [BEP 21 fields](../tracker/README.md#partial-seeds-and-counters).

### `destroy(cb?)`

Stop tracker, DHT (if owned), LSD, and clear timers.

## Events

- `peer` — `(peer, source, v2?)`. A true third argument identifies the truncated v2 swarm. `source` is `'tracker'`, `'dht'`, or `'lsd'`. In Node, `peer` is usually a `host:port` string.
- `dhtAnnounce` — a DHT announce round completed.
- `trackerAnnounce` — tracker announce update, with the observed external IP when supplied.
- `trackerError` — a tracker failure that can trigger tier rotation.
- `warning` — non-fatal tracker, DHT, or LSD issue.
- `error` — fatal subsystem error.

## License

MIT
