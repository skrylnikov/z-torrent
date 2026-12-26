# @z-torrent/core/manifest

Shared schema for version 1 of `zt-manifest.json`. Use `validateManifest(data)` to
parse unknown data into a `ZTManifest`. Invalid input throws a Zod error.
For a non-throwing result use `ztManifestSchema.safeParse(data)`.
