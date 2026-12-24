# Get started with Z-Torrent

Use the JavaScript engine in the browser. In Node.js you can choose JavaScript or Rust per client. The following example connects both engines on the same machine and verifies the received file without public trackers.

## Transfer a file between JavaScript and Rust

Use Node.js 24.11 or newer. Install both packages with optional dependencies enabled.

```sh
npm install @z-torrent/node @z-torrent/native
```

Save this as `transfer.mjs`, then run `node transfer.mjs`. The process prints the verified byte count and the temporary directory containing the file.

```js
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { mkdtemp } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { createClient } from '@z-torrent/node'

const root = await mkdtemp(join(tmpdir(), 'zt-demo-'))
const local = { dht: false, tracker: false, lsd: false, utp: false, natUpnp: false, natPmp: false }
const source = createClient({ ...local, engine: 'js' })
const target = createClient({ ...local, engine: 'rust', native: { root } })
const close = (client) => new Promise((resolve) => client.destroy(resolve))
const signal = AbortSignal.timeout(15000)

try {
  const data = Buffer.alloc(65553, 42)
  const seed = source.seed(data, { name: 'sample.bin', announce: [] })
  await once(seed, 'seed', { signal })
  const copy = target.add(seed.torrentFile, { path: root })
  const done = once(copy, 'done', { signal })
  await once(copy, 'ready', { signal })
  copy.addPeer('127.0.0.1:' + source.torrentPort)
  await done
  assert.ok(data.equals(Buffer.from(await copy.files[0].arrayBuffer())))
  console.log('Verified', data.length, 'bytes in', root)
} finally {
  await Promise.all([close(source), close(target)])
}
```

To reverse the transfer, set the source engine to `'rust'` and replace the target options with `{ ...local, engine: 'js' }`. Keep the download path on `target.add`. Both versions use TCP. The first client shares metainfo and a port directly with the second.

## Download and keep seeding in Node.js

Pass a magnet or a torrent file path as the first argument. Choose your own absolute download directory. This example uses the native entry to avoid loading the JS engine. The client continues seeding until you press Ctrl+C.

```js
import { resolve } from 'node:path'

import { createClient } from '@z-torrent/node/native'

const client = createClient({ native: { root: resolve('downloads') } })
client.on('error', console.error)
const torrent = client.add(process.argv[2])
torrent.once('done', () => console.log('Seeding', torrent.magnetURI))
process.once('SIGINT', () => client.destroy())
```

Without a root the native client removes its temporary files during shutdown. Set a separate `native.state_dir` for session persistence. For JS-only applications install just `@z-torrent/node`, import `createClient` from that package and pass `{ path: resolve('downloads') }` as the second argument to `client.add`. See [engine differences](../README.md#native-behavior).

## Stream video in a browser

```sh
npm install @z-torrent/browser
```

Serve the page over HTTPS or localhost. Copy `node_modules/@z-torrent/browser/dist/sw.min.js` to the site root or use the [Vite plugin](../../browser/README.md#vite--astro). The service worker handles range requests from the video element, so playback can start while the download is in progress.

The example below uses a bundler that resolves npm imports. For plain HTML, copy `node_modules/@z-torrent/browser/dist/z-torrent.min.js` next to the page and change the import to `'./z-torrent.min.js'`. Use a magnet for a video you can share, with at least one reachable WebRTC peer and a common WebSocket tracker. The browser cannot connect directly to a TCP-only seed.

```html
<form>
  <input name="magnet" placeholder="Magnet URI" required />
  <button>Stream</button>
</form>
<video controls></video>
<output></output>
<script type="module">
  import { ZTorrent } from '@z-torrent/browser/standalone'

  const client = new ZTorrent()
  const status = document.querySelector('output')
  const form = document.querySelector('form')
  const controller = await navigator.serviceWorker.register('/sw.min.js')
  await navigator.serviceWorker.ready
  client.createServer({ controller })
  client.on('error', (error) => {
    status.textContent = error.message
  })
  form.onsubmit = (event) => {
    event.preventDefault()
    status.textContent = 'Waiting for metadata'
    client.add(form.elements.magnet.value, (torrent) => {
      const file = torrent.files.find((item) => /\.(mp4|webm)$/i.test(item.name))
      if (!file) {
        status.textContent = 'No MP4 or WebM file found'
        return
      }
      file.streamTo(document.querySelector('video'))
      const update = () => {
        status.textContent = Math.round(torrent.progress * 100) + '% downloaded'
      }
      update()
      torrent.on('download', update)
      torrent.once('done', update)
    })
  }
</script>
```

## Seed a file

In the browser, pass a user-selected file to `seed`. Share the resulting magnet and keep the tab open.

```js
const input = document.querySelector('input[type=file]')
input.onchange = () => {
  if (input.files.length) client.seed(input.files[0], (torrent) => console.log(torrent.magnetURI))
}
```

In Node.js, pass a local file path to `client.seed`. The native engine stages external files under the download root. To serve browsers with a native seed, [enable WebRTC](../../../native/SESSION.md#browser-peers) and configure a signaling tracker.

[API](api.md) · [FAQ](faq.md) · [Sample torrents](free-torrents.md) · [Interoperability tests](../../../docs/interop.md)
