# @z-torrent/native

Prebuilt Rust engine for Z-Torrent. Install this package alongside `@z-torrent/node` with optional dependencies enabled. The loader selects a matching package for macOS arm64 or x64, Linux glibc x64 or arm64, or Linux musl x64. No install script runs.

```sh
npm install @z-torrent/node@0.3.0 @z-torrent/native@0.1.2
```

Use Node.js 24.11 or newer. The native entry skips the JS engine and its optional networking modules. With no explicit root the client removes downloaded files at shutdown. Set `native.root` to an absolute directory to keep them.

```js
import { createClient } from '@z-torrent/node/native'

const client = createClient()
client.on('error', console.error)
// Call client.destroy() at shutdown.
```

The main `@z-torrent/node` entry also supports `createClient({ engine: 'rust' })`. For manual configuration the loader exports `addonPath`. The loader and its platform packages must have identical versions.
