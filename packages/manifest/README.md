# @z-torrent/manifest

Validate version 1 Z-Torrent site manifests without installing a torrent client.

```sh
npm install @z-torrent/manifest
```

```ts
import { validateManifest, ztManifestSchema, type ZTManifest } from '@z-torrent/manifest'

const site: ZTManifest = validateManifest({
  version: 1,
  site: { name: 'Demo' },
  type: 'static',
})

const result = ztManifestSchema.safeParse(site)
if (!result.success) console.error(result.error.issues)
```

`validateManifest` throws a ZodError for invalid input. The package bundles the
validator and its types. Use `safeParse` to inspect issues across package boundaries
because a separately installed copy of Zod has its own error constructor.

`@z-torrent/core/manifest` re-exports the same API.
