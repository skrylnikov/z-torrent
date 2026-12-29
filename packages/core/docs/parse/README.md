# @z-torrent/core/parse

Parse torrent identifiers: magnet URIs, `.torrent` buffers, v1/v2 info hashes, and related helpers. Used by [Z-Torrent](https://github.com/skrylnikov/z-torrent).

## Install

```bash
npm install @z-torrent/core
```

## API

### `parse.decode(torrentId)`

Resolves a torrent id to a structured object. `torrentId` may be:

- A **40-character hex** v1 info hash or **32-character base32** hash
- A **64-character hex** v2 info hash
- A **magnet** or **stream-magnet** URI
- A **Uint8Array** / Buffer of a `.torrent` file or of a 20- or 32-byte raw hash
- An **object** already shaped like a parsed torrent (must include `infoHash` and/or `infoHashV2`)

Returns a `Promise<Instance>`. For **BitTorrent v2** ([BEP 52](https://www.bittorrent.org/beps/bep_0052.html)) files, the result includes `version`: `'v1' | 'v2' | 'hybrid'`, and may include root `piece layers`. Pure v2 torrents expose `infoHashV2` and usually no v1 `pieces` array; hybrid torrents include both.

```js
import { parse } from '@z-torrent/core/parse'

const fromHash = await parse.decode('d2474e86c95b19b8bcfdb92bc12c9d44667cfa36')
const fromMagnet = await parse.decode(
  'magnet:?xt=urn:btih:d2474e86c95b19b8bcfdb92bc12c9d44667cfa36'
)
```

### Metadata and file layout

`parseTorrentMetadata(bytes)` handles peer metadata, where BEP 52 piece layers may still be missing. A full multi-piece v2 torrent needs the matching layers. The client obtains them from peers through [hash exchange](../protocol/README.md#hash-exchange-and-piece-availability).

- BEP 17 `httpSeeds` are piece endpoints. BEP 19 `urlList` contains file mirrors.
- BEP 38 `similar` and `collections` identify possible local sources. The client verifies candidate data against the destination torrent.
- BEP 47 padding contributes to offsets. Symlink and executable attributes are metadata. Parsing does not create links or change permissions.
- BEP 49 `feed.items` addresses the visible file list after padding is removed. Use [feedItem](../../../node/docs/api.md#distributed-torrent-feeds) to read a complete selected entry.
- BEP 35 `signatures` are preserved when present. Parsing alone does not authenticate a publisher. See [signed torrent creation](../../../node/docs/create/README.md#publisher-signatures).

### `parseTorrentSync(torrentId)`

Synchronous decode accepts the same local identifiers and metainfo as `parse.decode`.

```js
import { parseTorrentSync } from '@z-torrent/core/parse'

const parsed = parseTorrentSync(torrentFileBuffer)
```

### `parse.encode(parsed)`

Builds a `.torrent` buffer from a parsed `Instance` (round-trip with `parse.decode` where supported).

### `parse.toMagnetURI` / `toMagnetURI`

Encode a minimal object (e.g. `{ infoHash }`) to a magnet URI (from `@z-torrent/core/magnet`).

### `toTorrentFile`

Alias for `parse.encode`.

### `remote(torrentId, [opts], callback)`

Callback-style API for ids that need async I/O: **Blob**, `http(s):` URL, or **filesystem path** (Node). The first decode attempt is synchronous for strings/buffers that already parse as magnets or hashes.

```js
import { remote } from '@z-torrent/core/parse'

remote('/path/to/file.torrent', (err, parsed) => {
  if (err) throw err
  console.log(parsed.infoHash)
})
```

For HTTP(S), optional `fetch`-style options can be passed as the second argument (when the third is the callback).

### Deprecated aliases

- `parseTorrent` — same as `decode`
- `decode` / `encode` — same as `parse.decode` / `parse.encode`

## CLI

The Node package exposes the `parse-torrent` binary:

```text
parse-torrent /path/to/file.torrent
parse-torrent "magnet:?xt=urn:btih:..."
parse-torrent --stdin
parse-torrent --raw /path/to/file.torrent
```

Install `@z-torrent/node` for the `parse-torrent` command.

## Types

```ts
import type { Instance } from '@z-torrent/core/parse'
```

## Requirements

Node.js **24+** (aligned with other Z-Torrent packages).

## License

MIT. Portions derive from [parse-torrent](https://github.com/webtorrent/parse-torrent) / WebTorrent LLC.
