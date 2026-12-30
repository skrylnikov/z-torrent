# Z-Torrent Documentation

Z-Torrent is a streaming torrent client for **Node.js** and the **web**. Z-Torrent
shares its JavaScript core across these environments. This reference describes the JS engine. For Node.js with Rust, see [the common client API and native options](../README.md#choosing-an-engine).

To use Z-Torrent in the browser, [WebRTC] support is required (Chrome, Firefox, Opera, Safari).

[webrtc]: https://en.wikipedia.org/wiki/WebRTC

## Protocol support

See the [BEP matrix](bep_support.md) for a feature-by-feature comparison. The Node package supports `createClient({ engine: 'js' })` and `createClient({ engine: 'rust' })`. The [engine settings table](../README.md#protocol-settings-by-engine) maps the options that differ. A browser client uses WebRTC and WebSocket signaling.

## Install

**Node.js**

```bash
npm install @z-torrent/node
```

**Browser** (bundled build with WebRTC and service worker support)

```bash
npm install @z-torrent/browser
```

## Quick Example

Browser (service worker + streaming to `<video>`):

```js
import { ZTorrent } from '@z-torrent/browser'

const client = new ZTorrent()

const torrentId =
  'magnet:?xt=urn:btih:08ada5a7a6183aae1e09d831df6748d566095a10&dn=Sintel&tr=udp%3A%2F%2Fexplodie.org%3A6969&tr=udp%3A%2F%2Ftracker.coppersurfer.tk%3A6969&tr=udp%3A%2F%2Ftracker.empire-js.us%3A1337&tr=udp%3A%2F%2Ftracker.leechers-paradise.org%3A6969&tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337&tr=wss%3A%2F%2Ftracker.btorrent.xyz&tr=wss%3A%2F%2Ftracker.fastcast.nz&tr=wss%3A%2F%2Ftracker.openwebtorrent.com'

const controller = await navigator.serviceWorker.register('./sw.min.js', {
  scope: './',
})
await navigator.serviceWorker.ready
client.createServer({ controller })

client.add(torrentId, (torrent) => {
  // Torrents can contain many files. Let's use the .mp4 file
  const file = torrent.files.find((file) => {
    return file.name.endsWith('.mp4')
  })

  // Display the file by adding it to the DOM. Supports video, audio, image, etc. files
  file.streamTo(document.querySelector('video'))
})
```

# Client API (`ZTorrent`)

The Node build exports `import { ZTorrent } from '@z-torrent/node'`. The browser build exports the same class from `@z-torrent/browser`.

## `ZTorrent.WEBRTC_SUPPORT`

Reports whether the client has a WebRTC transport. The Node.js JavaScript engine
requires the [optional WebRTC package](../README.md#webrtc-for-the-javascript-engine).

```js
if (ZTorrent.WEBRTC_SUPPORT) {
  // WebRTC is supported
} else {
  // Use a fallback
}
```

## `client = new ZTorrent([opts])`

Create a new `ZTorrent` instance.

If `opts` is specified, then the default options (shown below) will be overridden.

```js
{
  maxConns: Number,        // Set a fixed per-torrent peer limit (default adaptive)
  sessionPeerLimit: Number, // Shared peer limit across torrents (default 256)
  nodeId: String|Uint8Array,   // DHT protocol node ID (default=randomly generated)
  peerId: String|Uint8Array,   // Wire protocol peer ID (default=randomly generated)
  tracker: Boolean|Object, // Enable trackers (default=true), or options object for Tracker
  dht: Boolean|Object,     // Enable DHT (default=true), or options object for DHT
  lsd: Boolean,            // Enable BEP14 local service discovery (default=true)
  utPex: Boolean,          // Enable BEP11 Peer Exchange (default=true)
  natUpnp: Boolean | String, // Enable NAT port mapping via NAT-UPnP (default=true). NodeJS only
  natPmp: Boolean,         // Enable NAT port mapping via NAT-PMP (default=true). NodeJS only.
  webSeeds: Boolean,       // Enable BEP 17 and BEP 19 web seeds (default=true)
  utp: Boolean,            // BEP29 uTP (enabled by default with the optional utp-native binding)
  blocklist: Array|String, // List of IP's to block
  downloadLimit: Number,   // Max download speed (bytes/sec) over all torrents (default=-1)
  uploadLimit: Number,     // Max upload speed (bytes/sec) over all torrents (default=-1)
}
```

Set `tracker: { dnsPreferences: true }` in either Node engine to enable [BEP 34](tracker/README.md#dns-tracker-preferences). Leave this off to use the tracker URLs as supplied. The JavaScript tracker options also support `getAnnounceOpts` and proxy configuration. Use the [standalone discovery API](discovery/README.md) only if you manage peer discovery yourself.

For possible values of `opts.dht` see [@z-torrent/node/dht](https://github.com/skrylnikov/z-torrent/tree/main/packages/node/docs/dht).

For possible values of `opts.tracker` see [@z-torrent/node/tracker](https://github.com/skrylnikov/z-torrent/tree/main/packages/node/docs/tracker).

For possible values of `opts.blocklist` see [@z-torrent/node/load-ip-set](https://github.com/skrylnikov/z-torrent/tree/main/packages/core/docs/utils).

The Node.js JavaScript engine requires the [optional port mapping package](../README.md#automatic-port-mapping).
Each protocol can be disabled independently. When both are enabled, NAT-PMP is tried first
with UPnP as a fallback. Setting both to `false` skips loading the package entirely.

For `opts.natUpnp`, if set to `true`, a temporary mapping is used, if set to `permanent`, a permanent TTL will be used for UPNP if the router only supports permanent leases. NodeJS only.

For `opts.seedOutgoingConnections`, if set `true`, outgoing connections will be established while seeding, otherwise, only inbound connections will be responded to.

For `downloadLimit` and `uploadLimit` the possible values can be:

- `> 0`. The client will set the throttle at that speed
- `0`. The client will block any data from being downloaded or uploaded
- `-1`. The client will is disable the throttling and use the whole bandwidth available

## `client.add(torrentId, [opts], [function ontorrent (torrent) {}])`

Start downloading a new torrent.

`torrentId` can be one of:

- magnet uri (string)
- torrent file (Uint8Array)
- info hash (hex string or Uint8Array)
- parsed torrent (from [@z-torrent/core/parse](https://github.com/skrylnikov/z-torrent/tree/main/packages/core/docs/parse))
- http/https url to a torrent file (string)
- filesystem path to a torrent file (string) _(Node.js only)_

If `opts` is specified, then the default options (shown below) will be overridden.

```js
{
  announce: [String],        // Torrent trackers to use (added to list in .torrent or magnet uri)
  getAnnounceOpts: Function, // Custom callback to allow sending extra parameters to the tracker
  urlList: [String],         // BEP 19 file URLs
  httpSeeds: [String],       // BEP 17 piece endpoints
  superSeed: Boolean,        // BEP 16, requires a fully verified store and uploads
  maxWebConns: Number,       // Max number of simultaneous connections per web seed [default=4]
  path: String,              // Folder to download files to (default=`/tmp/z-torrent/`)
  private: Boolean,          // If true, client will not share the hash with the DHT nor with PEX (default is the privacy of the parsed torrent)
  store: Function,           // Custom chunk store (must follow [abstract-chunk-store](https://www.npmjs.com/package/abstract-chunk-store) API)
  destroyStoreOnDestroy: Boolean, // If truthy, client will delete the torrent's chunk store (e.g. files on disk) when the torrent is destroyed
  storeCacheSlots: Number,   // Number of chunk store entries (torrent pieces) to cache in memory [default=20]; 0 to disable caching
  storeOpts: Object,         // Custom options passed to the store
  addUID: Boolean,           // (Node.js only) If true, the torrent will be stored in it's infoHash folder to prevent file name collisions (default=false)
  skipVerify: Boolean,       // If true, client will skip verification of pieces for existing store and assume it's correct
  bitfield: Uint8Array,      // Preloaded numerical array/buffer to use to know what pieces are already downloaded (any type accepted by UInt8Array constructor is valid)
  preloadedStore: Function,  // Custom, pre-loaded chunk store (must follow [abstract-chunk-store](https://www.npmjs.com/package/abstract-chunk-store) API)
  strategy: String,          // Piece selection strategy, `rarest` or `sequential` (default=`sequential`)
  noPeersIntervalTime: Number, // The amount of time (in seconds) to wait between each check of the `noPeers` event (default=30)
  paused: Boolean,           // If true, create the torrent in a paused state (default=false)
  deselect: Boolean,         // If true, create the torrent with no pieces selected (default=false)
  alwaysChokeSeeders: Boolean // If true, client will automatically choke seeders if it's seeding. (default=true)
}
```

If `ontorrent` is specified, then it will be called when **this** torrent is ready to be
used (i.e. metadata is available). Note: this is distinct from the 'torrent' event which
will fire for **all** torrents.

If you want access to the torrent object immediately in order to listen to events as the
metadata is fetched from the network, then use the return value of `client.add`. If you
just want the file data, then use `ontorrent` or the 'torrent' event.

If you provide `opts.store`, it will be called as
`opts.store(chunkLength, storeOpts)` with:

- `storeOpts` - custom `storeOpts` specified in `opts`
- `storeOpts.length` - size of all the files in the torrent
- `storeOpts.files` - an array of torrent file objects
- `storeOpts.torrent` - the torrent instance being stored
- `storeOpts.path` - path to the store, based on `opts.path`
- `storeOpts.name` - the info hash of the torrent instance being stored
- `storeOpts.addUID` - boolean which tells the store if it should include an UID in it's file paths
- `storeOpts.rootDir` - _(browser only)_ [FileSystemDirectoryHandle](https://developer.mozilla.org/en-US/docs/Web/API/FileSystemDirectoryHandle) - if supported by the browser, allows the user to specify a custom directory to stores the files in, retaining the torrent's folder and file structure

**Note (browser only):** If you don't want to retain data across sessions, make sure to manually destroy the torrent store when the page closes (More on how below). This has to happen on the `beforeunload` event at latest, in order for the data to be removed. [About page lifecycles.](https://developers.google.com/web/updates/2018/07/page-lifecycle-api)

**Note:** Downloading a torrent automatically seeds it, making it available for download by other peers.

## `client.seed(input, [opts], [function onseed (torrent) {}])`

Create and seed a torrent in **Node.js**. In the browser, [load an existing torrent](../../browser/README.md#sharing-existing-data) and share its available pieces.

The JavaScript engine accepts a file or directory path, a named byte buffer, a File or Blob, a readable stream, or an array of supported inputs. See [creation options](create/README.md) for names, file layout and signing. For the Rust engine see [native input and storage rules](../README.md#native-behavior).

Use `protocolVersion: 'v1'` (default), `'v2'` or `'hybrid'`. For initial distribution, set `superSeed: true` on a JS seed or `native: { super_seed: true }` on the Rust client. This requires uploads and a complete verified store.

If `opts` is specified, it should contain the following types of options:

- options for [@z-torrent/node/create](https://github.com/skrylnikov/z-torrent/tree/main/packages/node/docs/create) (to allow configuration of the .torrent file that is created)
- options for `client.add` (see above)

If `onseed` is specified, it will be called when the client has begun seeding the file.

**Note:** Every torrent is required to have a name. If one is not explicitly provided
through `opts.name`, one will be determined automatically using the following logic:

- If all files share a common path prefix, that will be used. For example, if all file
  paths start with `/imgs/` the torrent name will be `imgs`.
- Otherwise, the first file that has a name will determine the torrent name. For example,
  if the first file is `/foo/bar/baz.txt`, the torrent name will be `baz.txt`.
- If no files have names (say that all files are Uint8Array or Stream objects), then a name
  like "Unnamed Torrent <id>" will be generated.

**Note:** Every file is required to have a name. For filesystem paths or W3C File objects,
the name is included in the object. For Uint8Array or Readable stream types, a `name` property
can be set on the object, like this:

```js
const buf = new Uint8Array('Some file content')
buf.name = 'Some file name'
client.seed(buf, cb)
```

## `client.on('add', function (torrent) {})`

Emitted when a torrent is added to client.torrents. This allows attaching to torrent events that may be emitted before the client 'torrent' event is emitted. See the torrent section for more info on what methods a `torrent` has.

## `client.on('remove', function (torrent) {})`

Emitted when a torrent is removed from client.torrents. See the torrent section for more info on what methods a `torrent` has.

## `client.on('torrent', function (torrent) {})`

Emitted when a torrent is ready to be used (i.e. metadata is available and store is
ready). See the torrent section for more info on what methods a `torrent` has.

## `client.on('error', function (err) {})`

Emitted when the client encounters a fatal error. The client is automatically
destroyed and all torrents are removed and cleaned up when this occurs.

Always listen for the 'error' event.

## `await client.remove(torrentId, [opts], [function callback (err) {}])`

Remove a torrent from the client. Destroy all connections to peers and delete all saved file metadata.

If `opts.destroyStore` is specified, it will override `opts.destroyStoreOnDestroy` passed when the torrent was added.
If truthy, `store.destroy()` will be called, which will delete the torrent's files from the disk.

If `callback` is provided, it will be called when the torrent is fully destroyed,
i.e. all open sockets are closed, and the storage is either closed or destroyed.

## `client.destroy([function callback (err) {}])`

Destroy the client, including all torrents and connections to peers. If `callback` is specified, it will be called when the client has gracefully closed.

## `client.torrents[...]`

An array of all torrents in the client.

## `await client.get(torrentId)`

Returns a promise which resolves the torrent with the given `torrentId`. Convenience method. Easier than searching
through the `client.torrents` array. Returns `null` if no matching torrent found.

## `client.downloadSpeed`

Total download speed for all torrents, in bytes/sec.

## `client.uploadSpeed`

Total upload speed for all torrents, in bytes/sec.

## `client.progress`

Total download progress for all **active** torrents, from 0 to 1.

## `client.ratio`

Aggregate "seed ratio" for all torrents (uploaded / downloaded).

## `client.throttleDownload(rate)`

Sets the maximum speed at which the client downloads the torrents, in bytes/sec.

`rate` must be bigger or equal than zero, or `-1` to disable the download throttle and
use the whole bandwidth of the connection.

## `client.throttleUpload(rate)`

Sets the maximum speed at which the client uploads the torrents, in bytes/sec.

`rate` must be bigger or equal than zero, or `-1` to disable the upload throttle and
use the whole bandwidth of the connection.

## `client.createServer([opts], force)`

Create an http server to serve the contents of this torrent, dynamically fetching the needed torrent pieces to satisfy http requests. Range requests are supported.
If `opts` is specified, it can have the following properties:

```js
{
  origin: String // Allow requests from specific origin. `false` for same-origin. [default: '*']
  hostname: String // If specified, only allow requests whose `Host` header matches this hostname. Note that you should not specify the port since this is automatically determined by the server. Ex: `localhost` [default: `undefined`]. NodeJS only.
  path: String // Overrides the default `/z-torrent` base path in Node.js.
  controller: ServiceWorkerRegistration // Accepts an existing service worker registration [await navigator.serviceWorker.getRegistration()]. Browser only. Required!
}
```

If `force` is specified, it can force the client to use a specific implementation for environments which run both Node and browser like NW.js or Electron. Allowed values:

```js
'browser' || 'node'
```

Visiting the root of the server `/` won't show anything. Visiting `/z-torrent/` will list all torrents. Access individual torrents at `/z-torrent/<infohash>` where `infohash` is the hash of the torrent. To access individual files, go to `/z-torrent/<infoHash>/<filepath>` where filepath is the file's path in the torrent.

Here is a usage example for Node.js:

```js
const client = new ZTorrent()
const magnetURI = 'magnet: ...'

const instance = client.createServer()
instance.server.listen(0) // start the server listening to a port
// 0 automatically finds an open port instead of forcing a potentially used one
client.add(magnetURI, (torrent) => {
  // create HTTP server for this torrent

  const url = torrent.files[0].streamURL
  console.log(url)
  // visit http://localhost:<port>/z-torrent/ to see a list of torrents

  // access individual torrents at http://localhost:<port>/z-torrent/<infoHash> where infoHash is the hash of the torrent
})

// later, cleanup...
instance.close()
client.destroy()
```

In the browser you need the service worker bundle from [@z-torrent/browser](https://github.com/skrylnikov/z-torrent/tree/main/packages/browser) (see that package’s README for `sw.min.js` / `import '@z-torrent/browser/sw'`).

Here is a user example for browser:

```js
const client = new ZTorrent()
const magnetURI = 'magnet: ...'
const player = document.querySelector('video')

const controller = await navigator.serviceWorker.register('./sw.min.js', {
  scope: './',
})
await navigator.serviceWorker.ready
client.createServer({ controller })

client.add(magnetURI, (torrent) => {
  const url = torrent.files[0].streamURL
  console.log(url)
  // visit <origin>/z-torrent/ to see a list of torrents, where origin is the worker registration scope.
  // access individual torrents at /z-torrent/<infoHash> where infoHash is the hash of the torrent
})

// later, cleanup...
client._server.close()
client.destroy()
```

Same service worker requirement as above — use [@z-torrent/browser](https://github.com/skrylnikov/z-torrent/tree/main/packages/browser).

# Torrent API

## `torrent.name`

Name of the torrent (string).

## `torrent.infoHash`

The 40-digit hexadecimal swarm identifier. For pure v2, the swarm ID uses the first 20 bytes of the SHA-256 info hash.

## `torrent.version` and `torrent.infoHashV2`

The version is `'v1'`, `'v2'` or `'hybrid'` once identified. The full v2 hash has 64 hexadecimal digits. A hybrid magnet carrying only `btih` can operate in the v1 swarm alone. Include `btmh` to identify the v2 swarm too. See [magnet encoding](../../core/docs/magnet/README.md).

## `torrent.magnetURI`

Magnet URI of the torrent (string).

## `torrent.torrentFile`

`.torrent` file of the torrent (Uint8Array).

## `torrent.torrentFileBlob`

`.torrent` file of the torrent (Blob). Useful for creating Blob URLs via `URL.createObjectURL(blob)`

## `torrent.announce[...]`

Array of all tracker servers. Each announce is an URL (string).

## `torrent.files[...]`

Padding entries are omitted. File offsets and piece hashes still include padding.
In the JS engine, magnet `so` indices refer to the original file order including padding.

## Swarm statistics

Both Node clients expose `await client.dhtScrape(hash)` and `await client.dhtSample(addr, target)`. Use a public 40-digit hexadecimal swarm ID for a scrape. Its `seeds` and `peers` are estimates. Sampling queries one node and returns a set of info hashes, a count and a retry interval. Either call can return `null`. See [DHT methods and limits](dht/README.md).

For tracker counters use the JS [standalone tracker client](tracker/README.md#scrape) or `await client.trackerScrape(announce, hashes)` on a native client. The native call accepts an HTTP(S) announce URL and 1–64 hex swarm IDs. Each returned entry has `complete`, `incomplete`, `downloaded` and optionally `downloaders`. Only subtract `downloaders` from `incomplete` when the tracker supplies both fields.

## Signed torrent updates

Both Node engines support [BEP 46](https://www.bittorrent.org/beps/bep_0046.html).
Enable DHT and use the same Ed25519 public key and optional salt for each revision.

```js
import { sign } from 'node:crypto'

// publicKey and privateKey are an existing Ed25519 KeyObject pair.
const key = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32).toString('hex')
const publication = { key, seq: 1, sign: (bytes) => sign(null, bytes, privateKey) }
const infoHash = torrent.version === 'v2' ? torrent.infoHashV2 : torrent.infoHash
const { magnet } = await client.publishUpdate(infoHash, publication)
const revision = await reader.resolveUpdate(magnet)
const copy = reader.add(magnet)
```

For v1 and hybrid torrents, pass the 40-digit v1 hash to `publishUpdate`.
For v2-only torrents, pass the full 64-digit `infoHashV2`. The 40-digit swarm ID
would be interpreted as a v1 hash. The v2 extension stores 32 bytes in `ih`
and resolves to `xt=urn:btmh:1220…`. Clients limited to the 20-byte BEP 46
format cannot follow these revisions.

`publishUpdate` returns the DHT target
`hash`, the number of successful writes `stored` and the stable publisher `magnet`.
The signing callback may return a promise. Supply `salt` as up to 64 bytes in hex.
Increase `seq` on each update. Optional `cas` specifies the expected previous sequence.

`resolveUpdate` returns the verified torrent `hash`, sequence `seq` and a pinned
`magnet` without starting a download. Use `reader.add(revision.magnet)` to download
that exact revision. Adding the publisher magnet performs a fresh lookup and pins
the result. Existing downloads never switch revisions automatically. The JS client
remembers up to 1024 publisher and salt pairs per session to reject rollbacks and
conflicts.

### Hourly DHT republication

Both Node engines support opt-in hourly refreshes following
[BEP 44](https://www.bittorrent.org/beps/bep_0044.html). The default is a single write.

```js
const update = await client.publishUpdate(infoHash, { ...publication, republish: true })
const item = await client.dhtPut(Buffer.from('5:hello'), { republish: true })

// Later, call client.stopRepublishing(update.hash) or client.stopRepublishing(item.hash).
```

`dhtPut` accepts a complete bencoded value up to 1000 bytes. Use byte strings
for portable immutable storage. For mutable values, pass the same signing options
as `publishUpdate`. The JS engine accepts signed byte strings, integers, lists
and dictionaries in canonical bencode. The standalone `dht.put` API does not
schedule hourly refreshes.

The client schedules up to 128 targets in memory after successful writes. It keeps
a copy of the value and signature, without retaining the signing callback. Refreshes
reuse the original sequence and omit CAS. A successful newer publication replaces
the previous schedule, so set `republish: true` on each revision to keep refreshing.

A newer or conflicting signed record found during refresh stops that schedule and
emits `warning`. Temporary failures emit `warning` and retry on the next hourly tick.
Use the returned DHT target `hash` to stop future writes. Stopping cannot retract
records already sent. Timers do not keep Node alive and are cleared on client shutdown.

### Signed data topics

Use `topic: true` to publish an arbitrary signed [BEP 44](https://www.bittorrent.org/beps/bep_0044.html)
value on its [BEP 50](https://www.bittorrent.org/beps/bep_0050.html) topic after
a successful write. This advertises the publisher's DHT endpoint. BEP 46 pointers
use topics automatically. For other values, omit the flag for ordinary storage.

```js
const salt = Buffer.from('news')
const stop = reader.dht.subscribeItem(Buffer.from(key, 'hex'), salt, (value, seq, sig) => {
  console.log(seq, value.toString('hex'), sig.toString('hex'))
})
await client.dhtPut(Buffer.from('d1:ni42ee'), {
  ...publication,
  salt: salt.toString('hex'),
  topic: true,
})
// Call stop() to unsubscribe.
```

Use a writable DHT with either Node engine on both clients. Use `Buffer.alloc(0)` for an unsalted
topic. The subscriber makes an initial lookup and listens for increasing signed
revisions. Each callback receives independent copies of the complete bencoded
value (up to 1000 bytes) and signature. Subscriptions advertise the reader's DHT
endpoint. Choose a separate salt for each independent stream. You can subscribe
before the first publication. Listeners for the same key and salt share a topic.
Calling `stop()` removes only that listener. Closing the client stops all listeners.

The native client needs a matching native library with `dht_subscribe` and
`dht_unsubscribe`. It delivers changes through the session event journal even
with no active torrents. Rapid changes may coalesce to the latest signed revision.
These subscriptions are in memory only.

### Watching a publisher or feed

Both Node engines accept a publisher magnet or the BEP 46 source of a BEP 49 feed.

```js
const unsubscribe = reader.subscribeUpdate(magnet, (revision) => {
  console.log(revision.seq, revision.hash, revision.magnet)
})
```

The first lookup starts immediately. The callback receives the first verified
revision and then only higher sequence numbers. No torrents are added or replaced.
For a feed, pass `torrent.feed.source` if present and trusted.

On a writable DHT, `subscribeUpdate` also joins the publisher's
[BEP 50](https://www.bittorrent.org/beps/bep_0050.html) topic. This advertises the
DHT endpoint under the topic target and lets peers push signed updates between
lookups. A successful `publishUpdate` keeps the publisher on the topic for at least
30 seconds. Each engine supports up to 256 active topics. At capacity, new torrent
subscriptions emit a warning and continue polling. Read-only nodes use polling only.

The optional third argument is the polling interval in milliseconds (default 900000,
range 60000–2147483647). Polls do not overlap. If updates arrive while an async
callback runs, only the newest pending revision is delivered after it finishes. Lookup and callback errors emit `warning` and polling continues.
A failed callback is not repeated for the same revision. Calling `unsubscribe()` or destroying
the client clears the timer and ignores pending lookup results. Subscriptions are
in memory only, limited to 1024 per client, and timers do not keep Node running.

## Distributed torrent feeds

For a [BEP 49](https://www.bittorrent.org/beps/bep_0049.html) torrent, `torrent.feed.items`
lists indices into `torrent.files`. Subdirectories contain metadata. The optional links
`source` (BEP 46), `prev` (previous head) and `archive_next` (older archive) are
reported as strings or `null`. Clients do not follow these links automatically.

After the selected file finishes, `await torrent.feedItem(index)` checks its size
(up to 64 MiB), SHA-1 and torrent metadata, then returns the original bytes.
It rejects incomplete files, invalid indices and non-torrent items. Reading an item
does not start its download or add a new torrent. Only add items from sources you trust.

## `torrent.pieces[...]`

Array of all pieces in the torrent. See documentation for `Piece` below to learn what
properties pieces have. Some pieces can be null.

## `torrent.pieceLength`

Length in bytes of every piece but the last one.

## `torrent.lastPieceLength`

Length in bytes of the last piece (<= of `torrent.pieceLength`).

## `torrent.timeRemaining`

Time remaining for download to complete (in milliseconds).

## `torrent.received`

Total bytes received from peers (_including_ invalid data).

## `torrent.downloaded`

Download progress in bytes, including locally verified data.

## `torrent.reusedBytes`

Payload bytes copied from related torrents during startup, excluding padding and
previously verified destination data. Both engines expose this counter.

The JS engine checks selected pieces against public torrents already open in the
same client. Either torrent may list the other's hash in `similar`, or they may
share a case-sensitive `collections` identifier. Matching file names and SHA-1
hints are candidates only. Each piece must pass the destination torrent's hashes
before it is copied. The Node file store skips nonempty destination files.
No hard links are created. Private torrents are excluded in both directions.

## `torrent.uploaded`

Total bytes uploaded to peers.

## `torrent.downloadSpeed`

Torrent download speed, in bytes/sec.

## `torrent.uploadSpeed`

Torrent upload speed, in bytes/sec.

## `torrent.progress`

Torrent download progress, from 0 to 1.

## `torrent.ratio`

Torrent "seed ratio" (uploaded / downloaded).

## `torrent.numPeers`

Number of peers in the torrent swarm.

## `torrent.maxWebConns`

Max number of simultaneous connections per web seed, as passed in the options.

## `torrent.path`

Torrent download location.

## `torrent.ready`

True when the torrent is ready to be used (i.e. metadata is available and store is
ready).

## `torrent.paused`

True when the torrent has stopped connecting to new peers. Note that this does
not pause new incoming connections, nor does it pause the streams of existing
connections or their wires.

## `torrent.done`

In JavaScript this means all files are complete. For selective downloads listen for `idle` when the requested ranges finish. The Rust adapter sets `done` from the native session's `finished` flag, so a completed selection can have both `done` and `partialSeed` set.

## `torrent.partialSeed`

True when the client has some verified data, all wanted pieces are present and the full torrent is incomplete. A BEP 21 partial seed advertises `upload_only` to peers. Its tracker event `paused` is independent of `torrent.pause()`.

## `torrent.reusedBytes`

Bytes reused from verified local data through BEP 38 hints. Related torrents can advertise `similar` hashes or shared `collections`. Reuse requires a successful check against the destination torrent.

## `torrent.length`

Sum of the files length (in bytes).

## `torrent.created`

Date of creation of the torrent (as a [Date](https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Date) object).

## `torrent.createdBy`

Author of the torrent (string).

## `torrent.comment`

A comment optionally set by the author (string).

## `torrent.destroy([opts], [callback])`

Remove the torrent from its client. Destroy all connections to peers and delete all saved file metadata.

If `opts.destroyStore` is specified, it will override `opts.destroyStoreOnDestroy` passed when the torrent was added.
If truthy, `store.destroy()` will be called, which will delete the torrent's files from the disk.

If `callback` is provided, it will be called when the torrent is fully destroyed,
i.e. all open sockets are closed, and the storage is either closed or destroyed.

## `torrent.addPeer(peer)`

Add a peer to the torrent swarm. This is advanced functionality. Normally, you should not
need to call `torrent.addPeer()` manually. The client will automatically find peers using
the tracker servers or DHT. This is just for manually adding a peer to the client.

This method should not be called until the `infoHash` event has been emitted.

Returns `true` if peer was added, `false` if peer was blocked by the loaded blocklist.

The `peer` argument must be an address string in the format `12.34.56.78:4444` (for
normal TCP/uTP peers), or a [`simple-peer`](https://github.com/feross/simple-peer)
instance (for WebRTC peers).

### HTTP seeds

The JavaScript engine reads up to 16 [BEP 17](https://www.bittorrent.org/beps/bep_0017.html)
endpoints from `httpseeds` and the `httpSeeds` option. Pass `httpSeeds` to `createTorrent`
to include them in a torrent file. They are omitted from magnet links.
Use trusted endpoints only. Set `webSeeds: false` on the client to disable automatic
HTTP requests to both kinds of web seeds.

## `torrent.addWebSeed(urlOrConn)`

Add a web seed to the torrent swarm. For more information on BitTorrent web seeds, see
[BEP19](http://www.bittorrent.org/beps/bep_0019.html).

In the browser, web seed servers must have proper CORS (Cross-origin resource sharing)
headers so that data can be fetched across domain.

The `urlOrConn` argument is either the web seed URL, or an object that provides a custom
web seed implementation. A custom conn object is a duplex stream that speaks the bittorrent
wire protocol and pretends to be a remote peer. It must have a `connId` property that
uniquely identifies the custom web seed.

## `torrent.removePeer(peer)`

Remove a peer from the torrent swarm. This is advanced functionality. Normally, you should
not need to call `torrent.removePeer()` manually. The client will automatically remove
peers from the torrent swarm when they're slow or don't have pieces that are needed.

The `peer` argument should be an address (i.e. "ip:port" string), a peer id (hex string),
or `simple-peer` instance.

## `torrent.select(start, end, [priority], [notify])`

Selects a range of pieces to prioritize starting with `start` and ending with `end` (both
inclusive) at the given `priority`. `notify` is an optional callback to be called when the
selection is updated with new data.

## `torrent.deselect(start, end)`

Remove the inclusive range from the ordinary selection. Independent streaming selections may still need those pieces. For file indices use `torrent.files[i].select()` or `.deselect()`. To start with no files selected pass `{ deselect: true }` to `add`.

## `torrent.invalidatePiece(index)`

Call this after a verified piece becomes unavailable. The index is zero-based. The client withdraws the piece from peers using BEP 54 and schedules it again if still selected. To keep it evicted, remove all selections covering that piece first. This operation does not erase the file.

In JavaScript the torrent must be ready and the index must be valid. Repeating the operation on a missing piece has no effect. Native operations are queued and read-only seeds reject withdrawal. Use a concrete client type for this method and `partialSeed`.

## `await torrent.load(streams)`

JavaScript only. Load one stream of chunks per file in torrent order. The client trusts the supplied data and marks the pieces verified. Only use this with previously verified input. [Browser example](../../browser/README.md#sharing-existing-data).

## `torrent.critical(start, end)`

Marks a range of pieces as critical priority to be downloaded ASAP. From `start` to `end`
(both inclusive).

## `torrent.pause()`

Temporarily stop connecting to new peers. Note that this does not pause new incoming
connections, nor does it pause the streams of existing connections or their wires.

## `torrent.resume()`

Resume connecting to new peers.

## `torrent.rescanFiles([function callback (err) {}])`

Verify the hashes of all pieces in the store and update the bitfield for any new valid
pieces. Useful if data has been added to the store outside the client, e.g. if another
process puts a valid file in the right place. Once the scan is complete,
`callback(null)` will be called (if provided), unless the torrent was destroyed during
the scan, in which case `callback` will be called with an error.

## `torrent.on('infoHash', function () {})`

Emitted when the info hash of the torrent has been determined.

## `torrent.on('metadata', function () {})`

Emitted when the metadata of the torrent has been determined. This includes the full
contents of the .torrent file, including list of files, torrent length, piece hashes,
piece length, etc.

## `torrent.on('ready', function () {})`

Emitted when the torrent is ready to be used (i.e. metadata is available and store is
ready).

## `torrent.on('warning', function (err) {})`

Emitted when there is a warning. This is purely informational and it is not necessary to
listen to this event, but it may aid in debugging.

## `torrent.on('error', function (err) {})`

Emitted when the torrent encounters a fatal error. The torrent is automatically destroyed
and removed from the client when this occurs.

**Note:** Torrent errors are emitted at `torrent.on('error')`. If there are no
'error' event handlers on the torrent instance, then the error will be emitted at
`client.on('error')`. This prevents throwing an uncaught exception (unhandled
'error' event), but it makes it impossible to distinguish client errors versus
torrent errors. Torrent errors are not fatal, and the client is still usable
afterwards. Therefore, always listen for errors in both places
(`client.on('error')` and `torrent.on('error')`).

## `torrent.on('idle', function () {})`

Emitted when the torrent has no more active selections to download, and starts idling
or seeding. This can happen when a file is fully downloaded, or when the desired pieces
have been downloaded.

## `torrent.on('done', function () {})`

In JavaScript this fires when all files are complete. The native adapter emits it when the current selection finishes. Check `partialSeed` before treating a native download as a complete seed.

Here is a usage example:

```js
torrent.on('done', () => {
  console.log('torrent finished downloading')
  for (const file of torrent.files) {
    // do something with file
  }
})
```

## `torrent.on('download', function (bytes) {})`

Emitted whenever data is downloaded. Useful for reporting the current torrent status, for
instance:

```js
torrent.on('download', (bytes) => {
  console.log('just downloaded: ' + bytes)
  console.log('total downloaded: ' + torrent.downloaded)
  console.log('download speed: ' + torrent.downloadSpeed)
  console.log('progress: ' + torrent.progress)
})
```

## `torrent.on('upload', function (bytes) {})`

Emitted whenever data is uploaded. Useful for reporting the current torrent status.

## `torrent.on('wire', function (wire) {})`

Emitted whenever a new peer is connected for this torrent. `wire` is an instance of
[@z-torrent/core/protocol](https://github.com/skrylnikov/z-torrent/tree/main/packages/core/docs/protocol), which is a
Node.js-style duplex stream to the remote peer. This event can be used to specify
[custom BitTorrent protocol extensions](https://github.com/skrylnikov/z-torrent/blob/main/packages/core/docs/protocol/README.md#extension-api).

Here is a usage example:

```js
import MyExtension from './my-extension'

torrent1.on('wire', (wire, addr) => {
  console.log('connected to peer with address ' + addr)
  wire.use(MyExtension)
})
```

See [@z-torrent/core/protocol](https://github.com/skrylnikov/z-torrent/blob/main/packages/core/docs/protocol/README.md#extension-api) for more
information on how to define a protocol extension.

## `torrent.on('noPeers', function (announceType) {})`

Emitted every couple of seconds when no peers have been found. `announceType` is either `'tracker'`, `'dht'`, `'lsd'`, or `'ut_pex'` depending on which announce occurred to trigger this event. Note that if you're attempting to discover peers from a tracker, a DHT, a LSD, and PEX you'll see this event separately for each.

## `torrent.on('verified', function (index) {})`

Emitted every time a piece is verified, the value of the event is the index of the verified piece.

# File API

Z-Torrent file objects closely mimic W3C [Files](https://developer.mozilla.org/en-US/docs/Web/API/File)/[Blobs](https://developer.mozilla.org/en-US/docs/Web/API/Blob) except for `slice` where instead you pass the offsets as objects to the arrayBuffer/stream/createReadStream functions.

## `file.name`

File name, as specified by the torrent. _Example: 'some-filename.txt'_

## `file.path`

File path, as specified by the torrent. _Example: 'some-folder/some-filename.txt'_

## `file.attributes`

Optional [BEP 47](https://www.bittorrent.org/beps/bep_0047.html) metadata shared by both engines.
`hidden` and `executable` are flags. `sha1` is a hexadecimal hint or `null`.
Only piece verification establishes integrity. `symlink` is a relative target path
or `null`. Links are zero-length entries. The client never creates symlinks or
applies executable permissions from torrent metadata.

## `file.length` or `file.size`

File length (in bytes), as specified by the torrent. _Example: 12345_

## `file.type`

Mime type of the file, falls back to `application/octet-stream` if the type is not recognized.

## `file.downloaded`

Total _verified_ bytes received from peers, for this file.

## `file.progress`

File download progress, from 0 to 1.

## `file.select([priority])`

Selects the file to be downloaded, at the given `priority`.
Useful if you know you need the file at a later stage.

## `file.deselect()`

Deselects the file's specific priority, which means it won't be downloaded unless someone creates a stream for it.

## `stream = file.createReadStream([opts])`

Create a [readable stream](https://nodejs.org/api/stream.html#stream_class_stream_readable)
to the file. Pieces needed by the stream will be prioritized highly and fetched from the
swarm first.

You can pass `opts` to stream only a slice of a file.

```js
{
  start: startByte,
  end: endByte
}
```

Both `start` and `end` are inclusive.

## `stream = file.stream(opts)`

Create a W3C [ReadableStream](https://devdocs.io/dom/readablestream)
to the file. Pieces needed by the stream will be prioritized highly and fetched from the
swarm first.

You can pass `opts` to stream only a slice of a file.

```js
{
  start: startByte,
  end: endByte
}
```

Both `start` and `end` are inclusive.

## `iterator = file[Symbol.asyncIterator]`

Create an [async iterator](https://devdocs.io/javascript/global_objects/symbol/asynciterator)
to the file. Pieces needed by the stream will be prioritized highly and fetched from the
swarm first.

You can pass `opts` to iterate only a slice of a file.

```js
{
  start: startByte,
  end: endByte
}
```

Both `start` and `end` are inclusive.

Example:

```js
for await (const chunk of file) {
  // do something with chunk
}
```

## `arrayBuffer = await file.arrayBuffer(opts)`

Get the file contents as a `ArrayBuffer`.

You can pass `opts` to get only a part of an ArrayBuffer.

```js
{
  start: startByte,
  end: endByte
}
```

```js
const data = await file.arrayBuffer()
console.log(data) // ArrayBuffer { [Uint8Contents]: <00 62 00 01>, byteLength: 4 }
```

## `blob = await file.blob(opts)`

Get a W3C `Blob` object which contains the file data.

Useful for creating Blob URLs via `URL.createObjectURL(blob)`.

You can pass `opts` to get only a part of an Blob.

```js
{
  start: startByte,
  end: endByte
}
```

## `file.streamTo(elem)` _(browser only)_

Call `client.createServer` with the active service worker first. Then call `file.streamTo(video)` to set the media element source to the file’s streaming URL. Seeking requests the corresponding file ranges. See the [browser setup](../../browser/README.md#service-worker).

Playback depends on both the container and the codecs available to the browser on the current system. Z-Torrent serves the file bytes without transcoding. Check `video.canPlayType(mimeType)` with a MIME type and codec parameters before choosing a file, and handle playback errors.

## `file.streamURL`

Call `client.createServer` first.

Returns the URL of the file which is recognized by the HTTP server.

This method is useful both for servers which run Z-Torrent or client apps. A few examples:

```js
const url = file.streamURL

// create download link
const a = document.createElement('a')
a.target = '_blank'
a.href = url
a.textContent = 'Download ' + file.name
document.body.append(a)

// render an image on a canvas
const canvas = document.getElementById('canvas')
const ctx = canvas.getContext('2d')
const img = new Image()
const loaded = new Promise((resolve) => (img.onload = resolve))
img.src = url
await loaded
ctx.drawImage(img)

// send the file URL to another device on the network which can then display the file remotely [nodejs only]
import networkAddress from 'network-address'

const networkURL = `http://${networkAddress()}:${client._server.port}${url}`
sendRemote(networkURL)
```

## `file.on('stream', function ({ stream, file, req }, function pipeCallback) {})`

This is advanced functionality.

Emitted every time when the HTTP server creates a new read stream. For example every time the user seeks a video. This allows you to find out what parts of the file the browser is requesting, and how it's requesting them. Additionally it allows you to manipulate the data that's being streamed.

Yields an object with 3 values and a function:

- object - information about the request,
  - `stream` - a [readable stream](https://nodejs.org/api/stream.html#stream_class_stream_readable) which the user can manipulate,
  - `file` - the file object that's being streamed,
  - `req` - all the request information which the browser made when requesting the data.
- function - if you pipe the `stream`, use this function to callback the piped stream **synchronously!** Otherwise the playback is likely to break.

Example usage:

```js
file.on('stream', ({ stream, file, req }, cb) => {
  if (req.destination === 'audio' && file.name.endsWith('.dts')) {
    const transcoder = new SomeAudioTranscoder()
    cb(transcoder)
    // do other things
  }
})
```

## `file.on('iterator', function ({ stream, file, req }, function transformCallback) {})`

This is advanced functionality.

Same as with the `stream` event this is emitted by the HTTP server when it creates an async iterator for the file's data. This is used for very low-level manipulation of the incoming data and they way it's generated for example you could potentially accelerate how fast and how much data is pulled from the torrent.

Yields an object with 3 values and a function:

- object - information about the request,
  - `iterator` - an [async iterator](https://devdocs.io/javascript/global_objects/symbol/asynciterator) which the user can manipulate,
  - `file` - the file object that's being streamed,
  - `req` - all the request information which the browser made when requesting the data.
- function - if you wish to transform the `iterator`, use this function to callback the transformed iterator **synchronously!** Otherwise the playback is likely to break.

Example usage:

```js
import par from 'it-parallel'

file.on('iterator', ({ iterator, file, req }, cb) => {
  const transform = par(iterator, { concurrency: 5, ordered: true })
  cb(transform)
})
```

## `file.includes(piece)`

Check if the piece number contains this file's data.

## `file.on('done', function () {})`

Emitted when the file has been downloaded.

# Piece API

## `piece.length`

Piece length (in bytes). _Example: 12345_

## `piece.missing`

Piece missing length (in bytes). _Example: 100_

# Wire API

## `wire.peerId`

Remote peer id (hex string)

## `wire.type`

Connection type ('webrtc', 'tcpIncoming', 'tcpOutgoing', 'utpIncoming', 'utpOutgoing', 'webSeed')

## `wire.uploaded`

Total bytes uploaded to peer.

## `wire.downloaded`

Total bytes downloaded from peer.

## `wire.uploadSpeed`

Peer upload speed, in bytes/sec.

## `wire.downloadSpeed`

Peer download speed, in bytes/sec.

## `wire.remoteAddress`

Peer's remote address. Only exists for tcp/utp peers.

## `wire.remotePort`

Peer's remote port. Only exists for tcp/utp peers.

## `wire.destroy()`

Close the connection with the peer. This however doesn't prevent the peer from simply re-connecting.
