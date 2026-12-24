# Z-Torrent

Stream verified pieces while a torrent downloads. Use JavaScript in the browser, choose JavaScript or Rust in Node.js, or embed the Rust engine in a native application. The Node clients share file ranges, async iteration, piece priorities and lifecycle events.

[Quick start](packages/node/docs/get-started.md) · [JavaScript API](packages/node/docs/api.md) · [Native sessions](native/SESSION.md) · [Benchmarks](native/bench/README.md#release-comparison) · [Live demo](https://z-torrent.xyz/) · [Site build](site/README.md)

## Choose a runtime

| Runtime                                                                     | Install                                          | When to use it                                      |
| --------------------------------------------------------------------------- | ------------------------------------------------ | --------------------------------------------------- |
| [Node.js](packages/node/README.md)                                          | `npm install @z-torrent/node`                    | JS wire plugins, custom stores and Node streams     |
| [Node.js with Rust](packages/node/README.md#choosing-an-engine)             | `npm install @z-torrent/node @z-torrent/native`  | Native TCP, optional µTP, WebRTC and HTTP playback  |
| [Browser](packages/browser/README.md)                                       | `npm install @z-torrent/browser`                 | WebRTC peers, Web Seeds and service worker playback |
| [Self-hosted server](server/README.md)                                     | Docker Compose                                   | Manage a persistent Rust queue from a browser      |
| [Rust](native/rust/README.md)                                               | `cargo add ztorrent-rust`                        | Async clients inside a Tokio runtime                |
| [C ABI](https://github.com/skrylnikov/z-torrent/releases/tag/native-v0.1.1) | Extract the header and shared libraries together | Embed in other languages without a Node process     |

Prebuilt Rust packages support macOS arm64 and x64, Linux glibc arm64 and x64, and Linux musl x64. Keep optional npm dependencies enabled. The native Node entry requires Node.js 24.11 or newer. [Blood](native/README.md) is a separate single-peer experiment.

## Download and seed in Node.js

Install both Node packages above. Save the example as `download.mjs` and run `node download.mjs ./example.torrent` or pass a magnet link. Set `ZTORRENT_ENGINE=js` to run the same code in JavaScript.

```js
import { resolve } from 'node:path'

import { createClient } from '@z-torrent/node'

const path = resolve('downloads')
const engine = process.env.ZTORRENT_ENGINE === 'js' ? 'js' : 'rust'
const client = createClient({ engine, native: { root: path } })
client.on('error', console.error)
const torrent = client.add(process.argv[2], { path })
torrent.once('ready', () => console.log(torrent.files.map((file) => file.name)))
torrent.once('done', () => console.log('Seeding', torrent.magnetURI))
process.once('SIGINT', () => client.destroy())
```

The main entry defaults to JS when `engine` is omitted. For Rust-only applications import `createClient` from `@z-torrent/node/native` to skip loading the JS engine. Specify a persistent download root before closing a native session. See [storage and API differences](packages/node/README.md#native-behavior).

## Browser

```js
import { ZTorrent } from '@z-torrent/browser/standalone'

const client = new ZTorrent()
client.on('error', console.error)
const input = document.querySelector('input[type=file]')
input.onchange = () => {
  if (input.files.length) client.seed(input.files[0], (torrent) => console.log(torrent.magnetURI))
}
```

Add a file input to the page and choose a file to seed. Browser peers need WebRTC and a shared signaling tracker. TCP-only seeds cannot connect directly. See [WebRTC setup for Rust](native/SESSION.md#browser-peers), [browser playback](packages/browser/README.md) and [tested interoperability](docs/interop.md).

## Performance

On an Apple M3 Pro, the published Node.js client transferred a 512 MiB file at a median **3,261 MiB/s with Rust** and **886 MiB/s with JS**. Combined sender and receiver CPU cost was **1.069** and **3.651 ms/MiB**, respectively. These are local TCP measurements with warm-up and seven rounds. Public swarms, disk persistence and browser WebRTC have different bottlenecks.

With both files in Linux tmpfs, the 2 GiB test reached **1,586 MiB/s in Node.js with Rust** and **564 MiB/s in JS**. The Rust engine used 63% less CPU per MiB. Both engines used their normal file APIs.

On the same Linux VM with disk-backed files, Node.js with Rust reached 1,582 MiB/s versus 465 MiB/s for JS at 512 MiB.

See the [comparison with WebTorrent, Rasterbar and Rakshasa](native/bench/README.md#release-comparison) for Linux, ranges, versions and raw samples.

## Packages

- [Core](packages/core), [wire protocol](packages/protocol), [metadata](packages/ut-metadata) and [peer exchange](packages/ut-pex)
- [Discovery](packages/discovery), [DHT](packages/dht), [trackers](packages/tracker) and [local discovery](packages/lsd)
- [Create](packages/create), [parse](packages/parse), [magnets](packages/magnet), [Merkle trees](packages/merkle-tree) and [utilities](packages/utils)
- [Site publishing](packages/publish), [portal SDK](packages/host-sdk) and [examples](examples)

## Debug logs

Debug namespaces follow **`@z-torrent/<package>:<scope>`** (for example `@z-torrent/protocol:wire` for the wire protocol, `@z-torrent/core:torrent` for the torrent engine). Use `*` segments to widen: `@z-torrent/core:*` for all core scopes, or `@z-torrent/*` for every package.

In **node**, set the `DEBUG` environment variable (comma-separated list is supported):

```bash
DEBUG=@z-torrent/protocol:wire node download.mjs ./example.torrent
DEBUG=@z-torrent/* node download.mjs ./example.torrent
DEBUG=* node download.mjs ./example.torrent
```

In the **browser**, enable debug logs by running this in the developer console:

```js
localStorage.setItem('debug', '@z-torrent/core:*')
// or all packages:
localStorage.setItem('debug', '@z-torrent/*')
```

Disable by running this:

```js
localStorage.removeItem('debug')
```

## Development

Use Node.js 26 (see `.node-version`) and the pnpm version pinned in `package.json`.
The packages support Node.js 24+. Installing the development tools requires at least
Node.js 24.11.0. CI checks both Node.js 24 and 26.

```sh
pnpm install --frozen-lockfile
pnpm run build
pnpm run typecheck
pnpm run lint
pnpm test
```

Run `pnpm run test-live` for network-dependent tests. For the browser suite, run
`pnpm run test:e2e:install` once and then `pnpm run test:e2e`.

Run `pnpm run test:interop` for local transfers with WebTorrent and libtorrent.
Install the Playwright browsers with `pnpm run test:webrtc:install`, then run
`pnpm run test:webrtc` for WebRTC transfers in Chromium, Firefox and WebKit.
See [interoperability tests](docs/interop.md) for setup, coverage and known gaps.

## License and credits

[MIT](LICENSE). Z-Torrent is maintained by [Dmitriy Skrylnikov](https://github.com/skrylnikov). Its JavaScript client started as a fork of [WebTorrent](https://github.com/webtorrent/webtorrent) by Feross Aboukhadijeh, WebTorrent, LLC and contributors. See the individual package licenses for original credits and the native archives for bundled dependency notices.
