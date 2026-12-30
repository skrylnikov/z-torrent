# @z-torrent/browser

Stream verified torrent data in a browser using WebRTC. Peers must support WebRTC and use a common WebSocket tracker for signaling. A TCP-only seed cannot serve the browser directly. For a Rust seed enable WebRTC and configure the same tracker. See [browser peers](https://github.com/skrylnikov/z-torrent/blob/main/native/SESSION.md#browser-peers).

Use this package for browser/SPA projects. For Node.js, use [`@z-torrent/node`](https://www.npmjs.com/package/@z-torrent/node).

## Torrent formats and discovery

The browser accepts v1, v2 and hybrid magnets and metainfo bytes. For a hybrid magnet, include both `btih` and `btmh`. Use a reachable `wss://` tracker on HTTPS pages. Browser discovery skips HTTP and UDP trackers, DHT, LSD and DNS TXT preferences. HTTP(S) web seeds can supply content when the server permits cross-origin access.

Use `so=0,2-4` in a magnet for selective downloads. Once the selection is complete, `torrent.partialSeed` distinguishes a partial seed from a complete download. See [protocol support](../node/docs/bep_support.md) and [WebRTC test coverage](../../docs/interop.md).

## Large seed libraries

Complete public v1 and v2 torrents can share one WebSocket session on `wss://tracker.z-torrent.xyz`. Registration uses binary batches and one periodic scrape keeps the session alive. The browser answers WebRTC offers and never advertises a TCP or µTP listener. Private, partial and hybrid torrents use ordinary signaling.

For a custom compatible root WebSocket URL, set `tracker: { library: true }`. Browsers cannot read WebSocket upgrade headers, so enable this only for trackers supporting [library sessions v1](../../apps/tracker/README.md). Set `library: false` to disable the extension.

The optional `getAvailability(trackerUrl, hashes)` export from `@z-torrent/browser/tracker` sends up to 256 public hashes to the HTTP tracker. Use a same-origin endpoint or a tracker that permits cross-origin JSON requests. Each hash maps to `{ seeds, webrtc }`. Only the WebRTC subset can serve browser peers directly.

## Sharing existing data

A browser client shares available pieces automatically. To create new metainfo use [Node.js](../node/docs/create/README.md) or [Rust](../../crates/engine/README.md). The browser client has no `client.seed()` method.

For a single-file torrent, supply the matching bytes as follows. Here `client` is a browser client and both arguments are `Uint8Array` values.

```js
async function shareVerifiedFile(client, metainfo, bytes) {
  const torrent = client.add(metainfo, { deselect: true })
  await torrent.load([[bytes]])
  return torrent.magnetURI
}
```

Only call `load()` with data you have already verified against the metainfo. It marks the supplied pieces as verified. Keep the tab open to serve peers.

## Install

```bash
npm install @z-torrent/browser
```

## Bundler-friendly entry (default)

The main and tracker ESM entries share a bundled copy of Simple Peer Lite that uses
the browser's WebRTC APIs. Installing `@z-torrent/browser` does not require the native
Node.js WebRTC binding. The bundler can still deduplicate `@z-torrent/core`, `streamx`,
`uint8-util` and `debug` across your application. The `events` package supplies the
EventEmitter used by `streamx` in browser builds.

```javascript
import { ZTorrent } from '@z-torrent/browser'

const client = new ZTorrent()
```

Types: `dist/index.d.ts`. For full client/torrent typings, depend on `@z-torrent/core` as well.

## Standalone pre-bundled build

For CDN, a plain `<script type="module">`, or any setup **without** a bundler, use the standalone subpath (self-contained, minified):

```javascript
import { ZTorrent } from '@z-torrent/browser/standalone'
```

This maps to `dist/z-torrent.min.js` and includes browser polyfills for transitive Node APIs.

## Service worker

Streaming and `createServer` require a service worker registered at a URL under your site origin (browsers do not load workers from bare `node_modules` URLs).

### Vite / Astro

Use the helper plugin from `@z-torrent/browser/vite`:

```javascript
import { zTorrentSW } from '@z-torrent/browser/vite'

export default defineConfig({
  vite: {
    plugins: [zTorrentSW()],
  },
})
```

By default it serves and emits `sw.min.js` at the site root. Register it with:

```javascript
const reg = await navigator.serviceWorker.register('/sw.min.js', { scope: '/' })
await navigator.serviceWorker.ready
client.createServer({ controller: reg })
```

Optional: `zTorrentSW({ fileName: 'z-torrent-sw.js' })` if you need a different filename.

### Without Vite

Copy `node_modules/@z-torrent/browser/dist/sw.min.js` into your static/public directory, or resolve the file via the package export `@z-torrent/browser/sw` and copy it in your build script.

### MIME and `<video>`

Playback in `<video>` needs a correct `Content-Type` on the service worker response. Built-in overrides include Matroska (e.g. `.mkv` → `video/x-matroska`); see `@z-torrent/core/utils/streaming-mime`.

## Example (full flow)

```javascript
import { ZTorrent } from '@z-torrent/browser'

const client = new ZTorrent()

const reg = await navigator.serviceWorker.register('/sw.min.js', { scope: '/' })
await navigator.serviceWorker.ready
client.createServer({ controller: reg })

client.add(magnetUri, (torrent) => {
  const file = torrent.files.find((f) => f.name.endsWith('.mp4'))
  file?.streamTo(videoElement)
})
```

When the media bitrate is known, pass `playbackBps` in **bytes per second**
as the second argument to `client.add`. For example, 6 Mbit/s corresponds to
`{ playbackBps: 750000 }`. This sets the playback windows and adjusts the
number of outstanding peer requests while a stream is active. Add
`deselect: true` for playback without a background download of the whole torrent.

For `<audio>` range requests to `.ogg`, `.oga` and `.opus` files, the browser
adapter reads the first two pieces on demand. This limits wasted transfers
when the decoder checks the end of the file or jumps during a seek. The
third sequential read restores the normal prefetch window. Cached pieces
and the final piece of the requested range are available without a probe delay.

## Scripts

- `pnpm run build` — bundler entry (`index.js`), standalone (`z-torrent.min.js`), service worker (`sw.min.js`), Vite plugin (`vite-plugin.js`)
- `pnpm run typecheck` — `tsc --noEmit`
- `pnpm test` — public API tests (run after build)
- `pnpm run test:webrtc` from the repository root — [local Chromium, Firefox and WebKit transfers](../../docs/interop.md#browser-webrtc) using standalone ESM, Vite and WebTorrent
