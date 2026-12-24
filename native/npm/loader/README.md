# @z-torrent/native

Prebuilt Rust engine for Z-Torrent. Install this package alongside `@z-torrent/node` with optional dependencies enabled. The loader selects a matching package for macOS arm64 or x64, Linux glibc x64 or arm64, or Linux musl x64. No install script runs.

```js
import { createClient } from '@z-torrent/node/native'

const client = createClient()
client.on('error', console.error)
// Call client.destroy() at shutdown.
```

The main `@z-torrent/node` entry also supports `createClient({ engine: 'rust' })`. For manual configuration the loader exports `addonPath`. The loader and its platform packages must have identical versions.
