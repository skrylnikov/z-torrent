# @z-torrent/host-sdk

## 0.2.2

### Patch Changes

- Consolidate the TypeScript engine into three packages. Replace standalone component imports with subpaths such as `@z-torrent/core/protocol`, `@z-torrent/node/dht` and `@z-torrent/browser/tracker`. Install `@z-torrent/node` for the create-torrent, parse-torrent and bittorrent-tracker commands. See docs/typescript-packages.md for the full migration table.

## 0.2.1

### Patch Changes

- [`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refresh engine setup and streaming documentation, correct Z-Torrent author metadata and include package MIT notices with original credits.

## 0.2.0

## 0.1.1

## 0.1.0

Requires Node.js 24 or newer.

## 0.0.16

### Patch Changes

- [#28](https://github.com/skrylnikov/z-torrent/pull/28) [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Add `@z-torrent/host-sdk`: a browser-only `ZTorrentHost` class that talks to the parent Z-Torrent portal over `postMessage`. Embedded sites (nested iframe) can hand the host a magnet URI or equivalent, wait for metadata/download progress callbacks, and receive per-file object URLs suitable for `<video>`, `<audio>`, or fetch-based playback.

  Exposes `isEmbedded` so pages can no-op when opened outside the portal. Aim is a minimal, typed bridge without pulling the full client into every hosted app bundle.
