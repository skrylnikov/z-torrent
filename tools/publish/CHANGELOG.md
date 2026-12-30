# @z-torrent/publish

## 0.2.9

### Patch Changes

- Update the Node and Core dependencies to 0.6.4.

## 0.2.8

### Patch Changes

- Update the Node and Core dependencies to 0.6.3.

## 0.2.7

### Patch Changes

- Update the Node and Core dependencies to 0.6.2.

## 0.2.6

### Patch Changes

- Update the Node and Core dependencies to 0.6.1.

## 0.2.5

### Patch Changes

- Update the Node and Core dependencies to 0.6.0.

## 0.2.4

### Patch Changes

- Update the Node and Core dependencies to 0.5.0.

## 0.2.3

### Patch Changes

- Use the 0.4.0 Node and core engines for adaptive peer connections.

## 0.2.2

### Patch Changes

- Consolidate the TypeScript engine into three packages. Replace standalone component imports with subpaths such as `@z-torrent/core/protocol`, `@z-torrent/node/dht` and `@z-torrent/browser/tracker`. Install `@z-torrent/node` for the create-torrent, parse-torrent and bittorrent-tracker commands. See docs/typescript-packages.md for the full migration table.

- Updated dependencies []:
  - @z-torrent/core@0.3.0
  - @z-torrent/node@0.3.0

## 0.2.1

### Patch Changes

- [`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refresh engine setup and streaming documentation, correct Z-Torrent author metadata and include package MIT notices with original credits.

- Updated dependencies [[`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a)]:
  - @z-torrent/create@0.2.1
  - @z-torrent/parse@0.2.1
  - @z-torrent/core@0.2.1
  - @z-torrent/utils@0.2.1

## 0.2.0

### Patch Changes

- Updated dependencies [[`2115d8d`](https://github.com/skrylnikov/z-torrent/commit/2115d8d05193a1a9aa4c2c3d0e617804be7d6732)]:
  - @z-torrent/core@0.2.0
  - @z-torrent/utils@0.2.0
  - @z-torrent/parse@0.2.0
  - @z-torrent/create@0.2.0

## 0.1.1

### Patch Changes

- Updated dependencies [[`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0), [`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0)]:
  - @z-torrent/create@0.1.1
  - @z-torrent/parse@0.1.1
  - @z-torrent/core@0.1.1
  - @z-torrent/utils@0.1.1

## 0.1.0

Requires Node.js 24 or newer.

### Patch Changes

- Updated dependencies [[`630fb7d`](https://github.com/skrylnikov/z-torrent/commit/630fb7d7d008518b0a4a171f26548c8f9c8a44f2)]:
  - @z-torrent/core@0.1.0
  - @z-torrent/parse@0.1.0
  - @z-torrent/create@0.1.0
  - @z-torrent/utils@0.1.0

## 0.0.16

### Patch Changes

- [#28](https://github.com/skrylnikov/z-torrent/pull/28) [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Add the `z-torrent-publish` package: a Node-oriented CLI (`z-torrent-publish`) and a small programmatic API to turn a static or SPA build directory into a `.torrent` plus an adjacent `zt-manifest.json` describing routing, fallbacks, and site metadata for the web portal.

  Supports config via `z-torrent.config` modules or flags, dry-run mode, and integration with existing `@z-torrent/create` / `@z-torrent/parse` / `@z-torrent/utils` pieces so manifests stay consistent with how the rest of the monorepo thinks about hosting.

- Updated dependencies [[`a5c4547`](https://github.com/skrylnikov/z-torrent/commit/a5c45475dc9fa0f0019390a020008039e3f86c4c), [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757), [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757), [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757)]:
  - @z-torrent/utils@0.0.16
  - @z-torrent/core@0.0.16
  - @z-torrent/create@0.0.16
  - @z-torrent/parse@0.0.16
