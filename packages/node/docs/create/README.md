# @z-torrent/node/create

Create BitTorrent `.torrent` files from files, folders, buffers, blobs, or readable streams. Used by [Z-Torrent](https://github.com/skrylnikov/z-torrent). This entry imports Node.js filesystem and signing modules. For browser transfers, [open existing metainfo](../../../browser/README.md#sharing-existing-data).

## Install

```bash
npm install @z-torrent/node
```

## Usage

```js
import fs from 'fs'
import { createTorrent } from '@z-torrent/node/create'

createTorrent('/path/to/folder', (err, torrent) => {
  if (!err) {
    // torrent is a Uint8Array with the .torrent payload
    fs.writeFileSync('my.torrent', torrent)
  }
})
```

A reasonable piece length (roughly ~1024 pieces) is chosen automatically unless you override it (see options below).

## API

### `createTorrent(input, [opts], callback)`

- **`input`**: string path, `File` / `Blob`, `Uint8Array`, Node.js `Readable`, or an array mixing those types. `FileList` is accepted. Paths only work in Node (not in the browser bundle).
- **`opts`**: optional. Shapes include:
  - `name`, `comment`, `createdBy`, `creationDate`
  - `private`, `pieceLength`, `maxPieceLength`
  - [BEP 38](https://www.bittorrent.org/beps/bep_0038.html) hints in `similar` (an array of 40-digit hexadecimal info hashes) and `collections` (an array of names, each 1–256 UTF-8 bytes). Up to 256 distinct hints total. These options write top-level fields without changing the info hash.
  - `announce`, `announceList`, `urlList`
  - `info` — extra keys merged into the info dictionary (e.g. `source` for cross-seeding)
  - `filterJunkFiles` — default `true`
  - `sslCert` — optional `ssl-cert` in info
  - `onProgress(hashedLength, totalLength)`
  - `signing` — local [publisher credentials](#publisher-signatures) and optional update URL
- **`callback`**: `(err, torrent?: Uint8Array) => void`

If `announce` / `announceList` are omitted, default trackers are added (including WebRTC `wss://` trackers for browser-oriented swarms).

### `parseInput(input, [opts], callback)`

Low-level helper: parses/normalizes input and returns the internal file list and whether the torrent is treated as single-file. The main consumer in this repo is the Node client when seeding.

### Distributed feeds

Use `createTorrent(directory, { feed: { items: ['b.torrent', 'a.torrent'] } }, callback)`
to publish a v1 feed. Only listed regular root files are included, in the specified order.
Each file has its own SHA-1 and ends on a piece boundary after padding. The default
piece length is 16 KiB. Optional `feed` keys are `prev`, `source`, `archive_next` and
`archive`. An archive cannot specify `prev` or `source`.

```sh
create-torrent ./head --feedItem b.torrent --feedItem a.torrent -o head.torrent
```

### `announceList`

Exported default tracker tier list (array of single-URL arrays), same as used when no custom announce options are passed.

### Types

`CreateTorrentOptions`, `FileItem`, and `CreateTorrentOptions`-related shapes are exported for TypeScript.

### BitTorrent v2 / hybrid ([BEP 52](http://www.bittorrent.org/beps/bep_0052.html))

Pass `protocolVersion` in options:

- `'v1'` (default) — classic SHA1 piece layer
- `'v2'` — metadata v2 only (SHA-256 merkle piece layer via [@z-torrent/core/merkle-tree](https://www.npmjs.com/package/@z-torrent/core))
- `'hybrid'` — v1 and v2 in one `.torrent` for compatibility

`pieceLength` for `v2` / `hybrid` is normalized to BEP 52 rules (power of two, ≥ 16 KiB leaf blocks). Hybrid torrents require each file to have a path.

**Memory:** for `v2` / `hybrid`, each source file is read fully into memory to build per-file merkle metadata (unlike the streaming SHA-1 path for plain `v1`). Very large inputs may need more RAM; consider raising Node memory limits or using `v1` for huge seeds until streaming merkle creation exists.

### Global: `WEBTORRENT_ANNOUNCE`

If set on `globalThis` to a string or `string[]`, those URLs are appended to the announce list. (Legacy name from WebTorrent; behaviour is the same for Z-Torrent.)

## CLI

The `create-torrent` binary is published with this package:

```text
create-torrent <file-or-directory> [-o out.torrent] [options]
```

Use `-o` to write a file; otherwise the torrent is written to stdout.

## Publisher signatures

Signing supports v1, v2 and hybrid torrents. A BEP 39 update URL requires v1 or hybrid metainfo. The JS parser preserves signature records. The SQLite-enabled native engine verifies publisher signatures and can follow updates. See the [native session](../../../../native/SESSION.md) for trust and subscription rules.

Use a dedicated RSA key and X.509 certificate to sign v1, hybrid or v2 torrents with [BEP 35](https://www.bittorrent.org/beps/bep_0035.html). The publisher ID uses reverse DNS notation. The certificate may be DER or PEM, must be current, and should permit digital signatures. Use a 2048–8192 bit RSA key in unencrypted PEM format. Keep the key outside the shared directory and restrict access to its owner.

If you need a new self-signed identity, run these commands once in a private directory. Use your own identifier in place of `org.example`. Keep the same certificate and key for subsequent releases.

```sh
umask 077
openssl req -x509 -newkey rsa:3072 -nodes -days 365 -subj /CN=org.example \
  -keyout publisher.key -out publisher.crt
openssl x509 -in publisher.crt -noout -fingerprint -sha256
```

Share the certificate fingerprint with subscribers through an independent channel. A self-signed certificate alone does not establish ownership of a domain.

```sh
create-torrent ./release -o release.torrent --protocolVersion hybrid \
  --signer org.example --signCert publisher.crt --signKey publisher.key \
  --updateUrl https://example.org/releases/latest
```

The same `signing` option works with `createTorrent` and the Node.js client's `seed` method.

```js
const signing = {
  id: 'org.example',
  certificatePath: 'publisher.crt',
  privateKeyPath: 'publisher.key',
  updateUrl: 'https://example.org/releases/latest',
}
createTorrent('./release', { signing }, (err, torrent) => {
  if (err) throw err
  fs.writeFileSync('release.torrent', torrent)
})
```

The certificate and optional update URL go into the info dictionary before signing and therefore affect the info hash. The RSA/SHA-256 signature covers that dictionary. Trackers and web seeds remain unsigned. Never put secrets in the update URL. Omit it for v2-only torrents or releases without a [BEP 39](https://www.bittorrent.org/beps/bep_0039.html) endpoint. Desktop and Server poll public HTTP(S) endpoints with the current hexadecimal hash in `info_hash` and expect a new signed torrent or HTTP 204.

## License

MIT
