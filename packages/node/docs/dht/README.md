# @z-torrent/node/dht

BitTorrent **mainline DHT** ([BEP 5](http://www.bittorrent.org/beps/bep_0005.html)) and **BEP 44** mutable/immutable store for JavaScript/TypeScript (Node.js).

Used by [Z-Torrent](https://z-torrent.xyz).

## Install

```bash
npm install @z-torrent/node
```

## Usage

```js
import { DHT } from '@z-torrent/node/dht'
import { magnet } from '@z-torrent/core/magnet'

const uri = 'magnet:?xt=urn:btih:e3811b9539cacff680e418124272177c47477157'
const parsed = magnet.decode(uri)

const dht = new DHT()

dht.listen(20000, () => {
  console.log('listening')
})

dht.on('peer', (peer, infoHash, from) => {
  console.log('peer', peer.host, peer.port)
})

dht.lookup(parsed.infoHash)
```

## API

### `new DHT([opts])`

Create a DHT client instance. Options include `bootstrap`, `nodeId`, `host`, `maxTables`, `maxValues` and `verify` (for BEP44).

Use `new DHT({ readOnly: true })` for BEP 43 with the built-in transport. The node marks outgoing queries with `ro=1`, ignores incoming queries, treats `announce()` as a lookup and rejects `put()`. A full node answers read-only queries without adding the sender to its routing table. For the Rust client use `native: { dht_read_only: true }`.

The built-in KRPC transport uses IPv4 UDP. Each query has a `timeout` in milliseconds
(default 2000), including DNS resolution. `concurrency` limits active requests (default 16).
Bootstrap searches use `backgroundConcurrency` (default one quarter of the limit, at least one).
The routing table uses `k` contacts per bucket (default 20). You can supply an IPv4 UDP
`socket` or inject a custom `krpc` implementation. Destroying the client closes its socket.

The peer cache holds up to `maxPeers` announcements across all info hashes (default 10000).
A repeat announcement refreshes the entry. The oldest entry is evicted first.
`maxAge` is measured in milliseconds since the last announcement (0 or Infinity disables expiry).
Lookups and UDP replies sample up to 100 distinct cached peers per info hash.

### Methods

- `listen([port], [address], [cb])` — bind UDP socket
- `address()` — `{ port, address, family }`
- `destroy([cb])`
- `addNode({ host, port, id? })` / `removeNode(id)`
- `lookup(infoHash, [cb])` — returns abort function
- `announce(infoHash, port, [cb])`
- `put(opts, [cb])` / `get(key, [opts], cb)` — BEP 44
- `toJSON()` — routing snapshot (nodes + cached values)

### Events

`ready`, `listening`, `peer`, `node`, `announce`, `warning`, `error`, `close`, and protocol hooks (`get_peers`, `find_node`, etc.).

## Scripts

- `pnpm run build` — bundle to `dist/`
- `pnpm run test` — offline tests under `test/*.test.ts`
- `pnpm run test-live` — network-dependent tests in `test/live/`
- `pnpm run typecheck` — `tsc --noEmit`

## License

MIT. See [LICENSE](LICENSE).
