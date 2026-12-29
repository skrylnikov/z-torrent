# @z-torrent/browser

Stream verified torrent data in a browser using WebRTC. Peers must support WebRTC and use a common WebSocket tracker for signaling. A TCP-only seed cannot serve the browser directly. For a Rust seed enable WebRTC and configure the same tracker. See [browser peers](https://github.com/skrylnikov/z-torrent/blob/main/native/SESSION.md#browser-peers).

Use this package for browser/SPA projects. For Node.js, use [`@z-torrent/node`](https://www.npmjs.com/package/@z-torrent/node).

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

## Scripts

- `pnpm run build` — bundler entry (`index.js`), standalone (`z-torrent.min.js`), service worker (`sw.min.js`), Vite plugin (`vite-plugin.js`)
- `pnpm run typecheck` — `tsc --noEmit`
- `pnpm test` — public API tests (run after build)
- `pnpm run test:webrtc` from the repository root — [local Chromium, Firefox and WebKit transfers](../../docs/interop.md#browser-webrtc) using standalone ESM, Vite and WebTorrent
