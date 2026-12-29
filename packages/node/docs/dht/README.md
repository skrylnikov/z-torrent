# @z-torrent/node/dht

BitTorrent **mainline DHT** ([BEP 5](http://www.bittorrent.org/beps/bep_0005.html)) and **BEP 44** mutable/immutable store for JavaScript/TypeScript (Node.js).

Used by [Z-Torrent](https://z-torrent.xyz).

## Choosing a DHT mode

The standalone `DHT` class belongs to the Node.js JavaScript engine. The [native session](../../../../native/SESSION.md) uses the Rust DHT. Browser clients do not open DHT sockets.

| Mode                     | JS client option           | Rust client option in Node         |
| ------------------------ | -------------------------- | ---------------------------------- |
| Disabled                 | `dht: false`               | `dht: false`                       |
| Read-only queries        | `dht: { readOnly: true }`  | `native: { dht_read_only: true }`  |
| Explicit local addresses | `dht: { bindAddress: ip }` | `native: { dht_bind: [ip1, ip2] }` |

Dual-stack support (BEP 32) handles IPv4 and IPv6. Multiple-address operation (BEP 45) in Rust gives each configured local IP its own node identity, routing state and checkpoint. Desktop and Server accept the same addresses through `ZT_DHT_BIND`. Read-only mode still sends network queries. Publishing and signed push topics need a writable node.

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

#### IPv6 DHT

The built-in UDP transport supports [BEP 32](https://www.bittorrent.org/beps/bep_0032.html). It defaults to dual stack when IPv6 is available. Both families share one port and node ID, with separate routing buckets and announce tokens. Bootstrap requests both `nodes` and `nodes6`. Replies advertise peers of the requesting family. The client also accepts mixed peer lists.

Use `new DHT({ family: 4 })` or `new DHT({ family: 6 })` for one network. Specify `bindAddress` or pass a local IP to `listen(port, address)` to select a stable source on a multihomed host. With the JS torrent client the DHT inherits a numeric `tcpHost` unless overridden. IPv6 bootstrap strings use brackets, for example `[2001:db8::1]:6881`. In objects use `{ host: '2001:db8::1', port: 6881 }` without brackets.

#### Limits

Each query has a `timeout` in milliseconds
(default 2000), including DNS resolution. `concurrency` limits active requests (default 16).
Bootstrap searches use `backgroundConcurrency` (default one quarter of the limit, at least one).
Each family uses `k` contacts per bucket (default 20). For a supplied UDP
`socket`, specify its `family` explicitly (default 4). You can also inject a custom `krpc` implementation. Destroying the client closes its socket.

The JS node caches up to `maxValues` BEP 44 items and `maxTables` lookup tables (1,000 each by default). These limits are separate from the peer cache. A full Rust DHT node holds up to 512 items in memory for two hours after an accepted write or identical signed refresh. Restarting clears the item store. A persisted routing table does not restore published values. See [hourly republication](../api.md#hourly-dht-republication).

The peer cache holds up to `maxPeers` announcements across all info hashes (default 10000).
Each info hash holds at most 6,000 IP addresses. A repeat announcement from the same IP
updates its port and seed status. The oldest entry is evicted first.
`maxAge` is measured in milliseconds since the last announcement (0 or Infinity disables expiry).
Lookups sample up to 100 distinct cached peers per info hash. The list returned by `get_peers` is trimmed to fit a 1024-byte datagram.

### Methods

- `listen([port], [address], [cb])` — bind UDP socket
- `address()` — `{ port, address, family }`
- `destroy([cb])`
- `addNode({ host, port, id? })` / `removeNode(id)`
- `lookup(infoHash, [cb], [{ noseed: true }])` — prefer downloaders, returns an abort function
- `announce(infoHash, port, [cb], [{ seed: true }])` — announce a complete copy
- `await dht.scrape(infoHash)` — [BEP 33 estimates](#dht-scrapes)
- `put(opts, [cb])` / `get(key, [opts], cb)` — BEP 44
- `toJSON()` — routing snapshot (nodes + cached values)

### Node identity

The built-in transport implements [BEP 42](https://www.bittorrent.org/beps/bep_0042.html).
`dht.nodeId` remains the base ID. Use `dht.nodeIdFor(host)` for the ID sent to a destination
IP. The prefix follows the public address of the listening socket or an external IP
confirmed by replies to our own queries. IPv4 and IPv6 use separate IDs and routing buckets.

Each family tracks up to 32 votes for ten minutes, one per IPv4 /24 or IPv6 /48.
An address needs a majority from at least three networks. Local addresses are exempt.
The node answers legacy queries and can discover peers through legacy nodes. Public nodes
with mismatched IDs do not count as successful lookup contacts and cannot receive
`announce_peer` or BEP 44 writes from this client. A lookup can therefore find peers
even when an announcement fails for lack of eligible nodes.

Use [client.dhtPut](../api.md#hourly-dht-republication) for optional hourly
republication of BEP 44 and BEP 46 items in either Node engine.

### Signed torrent updates

See the [Node client API](../api.md#signed-torrent-updates) for publishing and
resolving BEP 46 magnets. The standalone JS DHT accepts the signed dictionary
`{ ih: Buffer }` for a 20-byte info hash in addition to byte-string BEP 44 values.
It verifies mutable records with Ed25519 by default. A BEP 46 result exposes
`v.ih`. Byte-string results retain a Buffer in `v`. Other signed values expose
`v.encoded` with the original canonical bencode. To publish an integer, list
or dictionary directly, use `dht.put({ v: { encoded: bytes }, k, seq, sign, topic: true }, cb)`.
The 1000-byte topic limit includes bencode framing.

### BEP 50 topics

On either writable Node engine, `dht.subscribeTopic(key, salt, (hash, seq) => ...)` joins
a BEP 46 topic and returns a function that leaves it. Use a 32-byte public key
and a salt of up to 64 bytes, both as Buffers. The callback receives a hexadecimal
torrent hash and a sequence number. Use [client.subscribeUpdate](../api.md#watching-a-publisher-or-feed)
for initial resolution and polling fallback. Set `topic: true` on a signed
`client.dhtPut` (or the standalone JS `dht.put`) to propagate it after successful storage.

For arbitrary mutable data use [dht.subscribeItem](../api.md#signed-data-topics).
It first looks up the current record in the mainline DHT and delivers verified
values as `(encodedValue, seq, signature)`. The torrent-specific listener
receives only valid BEP 46 pointers.

The public DHT handles rendezvous via `get_peers` and `announce_peer`. Each
topic uses a separate routing table, write tokens and a 20-byte KRPC channel.
Both engines forward verified BEP 44 records with increasing sequences.
Each keeps one value per topic, up to 256 tokens and four concurrent syncs per topic.

### DHT sampling

Both Node engines expose `await client.dhtSample(addr, target)`. The standalone JS
equivalent is `await dht.sampleInfohashes(addr, target)`. Supply a numeric endpoint
like `[::1]:6881`. The optional 40-digit hexadecimal target selects nearby contacts,
not the sampled hashes. Omit it for a random target.

A [BEP 51](https://www.bittorrent.org/beps/bep_0051.html) reply contains the node
`id`, a total swarm count `num`, hexadecimal `samples`, nearby `nodes` and an
`interval` in seconds. A timeout or unsupported query returns `null`. An empty
`samples` array is a valid reply. Concurrent or early retries to the same endpoint
are rejected. Sampling runs on demand and never queues torrents.

The JS responder samples distinct info hashes from its peer cache. Above 24 swarms
it returns a random subset of 24 and asks callers to wait 300 seconds. Read-only
nodes do not answer inbound queries.

### DHT scrapes

```js
const stats = await client.dhtScrape(infoHash)
if (stats) console.log(stats.seeds, stats.peers, stats.responses)
```

Both Node engines support `client.dhtScrape` with a 40-character hexadecimal public info hash.
The standalone JS DHT also accepts a 20-byte buffer or a full v2 hash, truncated to 20 bytes.
A scrape sends the hash to DHT nodes without announcing this client or emitting peer events.
The client rejects known private torrents. Only use the standalone DHT for public hashes.

[BEP 33](https://www.bittorrent.org/beps/bep_0033.html) estimates distinct IPs for seeds
and downloaders (`peers`) by merging Bloom filters. Clients sharing an IP can count as one.
`responses` counts usable filter pairs. The result is `null` if no node provided one.
Scrapes run on demand with background concurrency. A torrent announces as a seed only
when every piece is verified.

### Events

`ready`, `listening`, `peer`, `node`, `announce`, `warning`, `error`, `close`, and protocol hooks (`get_peers`, `find_node`, etc.).

## Scripts

- `pnpm run build` — bundle to `dist/`
- `pnpm run test` — offline tests under `test/*.test.ts`
- `pnpm run test-live` — network-dependent tests in `test/live/`
- `pnpm run typecheck` — `tsc --noEmit`

## License

MIT. See [LICENSE](LICENSE).
