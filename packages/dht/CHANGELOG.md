## [11.0.11](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.10...v11.0.11) (2025-09-14)

## 0.2.1

### Patch Changes

- [`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refresh engine setup and streaming documentation, correct Z-Torrent author metadata and include package MIT notices with original credits.

## 0.2.0

## 0.1.1

## 0.1.0

Requires Node.js 24 or newer. Avoid sending an announce reply if an event handler has already closed the DHT socket.

## 0.0.16

## 0.0.15

## 0.0.14

## 0.0.13

## 0.0.12

### Patch Changes

- [`524498f`](https://github.com/skrylnikov/z-torrent/commit/524498ff7dd37ae04ed16a73d6d38edd76efc1c8) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Replace `node:crypto` and `sync-sha1` with `@noble/hashes` in `@z-torrent/parse`, `@z-torrent/merkle-tree`, and `@z-torrent/dht` for SHA-1 and SHA-256. Improves browser bundling (avoids `crypto-browserify` / broken CJS `exports` in production Vite/Rollup builds).

## 0.0.11

## 0.0.10

### Patch Changes

- [`f50e9c1`](https://github.com/skrylnikov/z-torrent/commit/f50e9c1961d06ff0cbf1ab9d9a6d6b4809e7d75d) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix publish

## 0.0.9

## 0.0.8

### Patch Changes

- [#16](https://github.com/skrylnikov/z-torrent/pull/16) [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - **Debug namespaces**
  - All `debug` logger namespaces now use `@z-torrent/<package>:<scope>` (aligned with workspace package names).
  - **Breaking for debugging only:** previous `DEBUG` values (`webtorrent*`, `bittorrent-*`, `torrent-discovery`, `ut_metadata`, etc.) no longer match. Use e.g. `DEBUG=@z-torrent/core:*`, `DEBUG=@z-torrent/protocol:wire`, or `DEBUG=@z-torrent/*`.

  **Docs**
  - Root [README.md](README.md) and [AGENTS.md](AGENTS.md) updated with the new convention and examples.

## 0.0.7

### Patch Changes

- [#14](https://github.com/skrylnikov/z-torrent/pull/14) [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b) Thanks [@skrylnikov](https://github.com/skrylnikov)! - DHT announce and compatibility updates for hybrid / v2 info hashes. Update README.

## 0.0.6

### Patch Changes

- [#13](https://github.com/skrylnikov/z-torrent/pull/13) [`e4f99ec`](https://github.com/skrylnikov/z-torrent/commit/e4f99ec801589e1186c0b33fe57432666d9d938c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Cross-cutting refactor of the z-torrent stack: platform-agnostic core updates, Node and browser entrypoints, tracker/DHT packaging, parse coverage, and repo tooling.

  ### Core (`@z-torrent/core`)
  - Add torrent identity helpers and align client, torrent, selections, file iterators, peer, rarity map, server base, and web connection plumbing with the shared interfaces and types.
  - Extend tests for client behavior and selections; add shims for untyped dependencies.

  ### Node client (`@z-torrent/node`)
  - **API:** drop the default export; use `import { WebTorrent } from '@z-torrent/node'`.
  - Trim direct `package.json` dependencies to what this package imports; keep the protocol stack on core.
  - Remove legacy root `index.js` and `tsconfig.worker.json`.
  - Use ECMAScript private fields where appropriate on `ConnPool`, server, and selections-related code; implement `address()` on `ConnPool` for the core `ConnectionPool` contract.
  - Add `typecheck` (`tsc --noEmit`) and dependency shims.
  - Tests: named `WebTorrent` import; magnet helpers (`stripMagnetV2Xt`, `expectSameMagnet`) for optional v2 `xt=urn:btmh:…`.
  - Fix `Selections.remove` for overlapping intervals that could yield invalid ranges.

  ### Create torrent (`@z-torrent/create`)
  - **Behavior:** when no name can be inferred, use the fixed string `Unnamed Torrent` instead of appending `Date.now()`, so identical inputs yield stable info hashes and predictable duplicate detection.

  ### Browser (`@z-torrent/browser`)
  - Rework worker/server/discovery wiring and platform surface; separate TypeScript configs for the worker bundle.
  - Add public API coverage and service-worker / shim typings where needed.

  ### DHT (`@z-torrent/dht`)
  - Remove the package-level `server` entry; consolidate around the client-focused API.
  - Refresh and slim the test suite; update typings (e.g. SHA1/sync helpers).

  ### Tracker (`@z-torrent/tracker`)
  - Replace legacy `.js` entrypoints with TypeScript modules for HTTP, UDP, and WebSocket clients and servers.
  - Add browser-oriented build entry and stubs where the full stack is unavailable; extend tsdown configuration.

  ### Parse (`@z-torrent/parse`)
  - Improve BitTorrent v2 coverage (fixtures and tests) and related type definitions.

  ### Discovery, protocol, LSD, ut-metadata
  - Align packages with the updated core, tracker, and DHT surfaces (READMEs, manifests, tests, and small API tweaks).

  ### Repository and examples
  - Update root ESLint, Turbo, and workspace `package.json` scripts/deps as needed.
  - Refresh `examples/sintel-landing` and `examples/torrent-backup` (Docker, README, Astro config, service worker, torrent demo).

## 0.0.5

### Patch Changes

- [#7](https://github.com/skrylnikov/z-torrent/pull/7) [`2973e65`](https://github.com/skrylnikov/z-torrent/commit/2973e650b85b72725386a83ac5331f8d429e4117) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix release workflow

## 0.0.4

### Patch Changes

- [#5](https://github.com/skrylnikov/z-torrent/pull/5) [`e0e83e3`](https://github.com/skrylnikov/z-torrent/commit/e0e83e3eb2155e440a12ae9cf80b350c08a5a231) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix release workflow

## 0.0.3

### Patch Changes

- [#3](https://github.com/skrylnikov/z-torrent/pull/3) [`9ac5074`](https://github.com/skrylnikov/z-torrent/commit/9ac5074d5623ee527225f0ec96cd1f4a20d32d9c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix deploy to npm

## 0.0.2

### Patch Changes

- [#1](https://github.com/skrylnikov/z-torrent/pull/1) [`2955737`](https://github.com/skrylnikov/z-torrent/commit/2955737ff54a17984d6a1e96f2f69dceef3909d8) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Added
  - LICENSE (MIT) and README.md files to @z-torrent/core package
  - LICENSE (MIT) file to @z-torrent/browser package

  Changed
  - Added files field to all package.json files to explicitly define npm publish contents:
    - All updated packages now include: dist, README.md, and LICENSE
    - Packages that have a CHANGELOG.md file also include it in the published contents
    - @z-torrent/node and @z-torrent/dht: also include AUTHORS.md
    - @z-torrent/tracker: also includes AUTHORS.md and CONTRIBUTING.md
    - @z-torrent/fixtures: also includes fixtures directory

  Removed
  - Deleted 12 .npmignore files (redundant when using files field in package.json)

### Bug Fixes

- **deps:** update dependency debug to ^4.4.3 ([#315](https://github.com/webtorrent/bittorrent-dht/issues/315)) ([26e16da](https://github.com/webtorrent/bittorrent-dht/commit/26e16dafd8c444a12261bccf86e6d9fdd9022194))

## [11.0.10](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.9...v11.0.10) (2025-05-14)

### Bug Fixes

- **deps:** update dependency debug to ^4.4.1 ([#309](https://github.com/webtorrent/bittorrent-dht/issues/309)) ([4b512bd](https://github.com/webtorrent/bittorrent-dht/commit/4b512bd1b6f068b64c2e8c1e4a82645c62890688))

## [11.0.9](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.8...v11.0.9) (2024-12-07)

### Bug Fixes

- **deps:** update dependency debug to ^4.4.0 ([#308](https://github.com/webtorrent/bittorrent-dht/issues/308)) ([bb80624](https://github.com/webtorrent/bittorrent-dht/commit/bb80624b199c17a33178e4c6a82af5f55ad560ad))

## [11.0.8](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.7...v11.0.8) (2024-09-07)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.7 ([77bce23](https://github.com/webtorrent/bittorrent-dht/commit/77bce23e44ffe725a453a08d3c62a6f90345426e))

## [11.0.7](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.6...v11.0.7) (2024-07-28)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.6 ([6241c8f](https://github.com/webtorrent/bittorrent-dht/commit/6241c8f304ab944df0c65f2a8ceaf731ae8c9bac))

## [11.0.6](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.5...v11.0.6) (2024-06-01)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.5 ([6d434cd](https://github.com/webtorrent/bittorrent-dht/commit/6d434cdee1a7984091084774830eb125cb4b2cf7))

## [11.0.5](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.4...v11.0.5) (2023-08-10)

### Bug Fixes

- **deps:** update dependency bencode to v4 ([#279](https://github.com/webtorrent/bittorrent-dht/issues/279)) ([3bd9db7](https://github.com/webtorrent/bittorrent-dht/commit/3bd9db72dfe0832ba4ec7a4e468f0a1ef4348137))

## [11.0.4](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.3...v11.0.4) (2023-02-01)

### Bug Fixes

- **deps:** update dependency bencode to ^3.0.3 ([#267](https://github.com/webtorrent/bittorrent-dht/issues/267)) ([b863214](https://github.com/webtorrent/bittorrent-dht/commit/b86321419cd771946b085d39b51b4d697c792578)), closes [#268](https://github.com/webtorrent/bittorrent-dht/issues/268)

## [11.0.3](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.2...v11.0.3) (2023-01-26)

### Bug Fixes

- webpack builds ([#266](https://github.com/webtorrent/bittorrent-dht/issues/266)) ([4b9a880](https://github.com/webtorrent/bittorrent-dht/commit/4b9a880a89d8a70174056a02ca4cfdb094ee36ae))

## [11.0.2](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.1...v11.0.2) (2023-01-25)

### Bug Fixes

- **deps:** update dependency bencode to v3 ([#258](https://github.com/webtorrent/bittorrent-dht/issues/258)) ([cf0135e](https://github.com/webtorrent/bittorrent-dht/commit/cf0135e45febbe6f302c5746b86d38cbbb24c2e7))

## [11.0.1](https://github.com/webtorrent/bittorrent-dht/compare/v11.0.0...v11.0.1) (2022-12-14)

### Performance Improvements

- drop rusha, fix typo ([#257](https://github.com/webtorrent/bittorrent-dht/issues/257)) ([8cb79c6](https://github.com/webtorrent/bittorrent-dht/commit/8cb79c6c9e7e0c0e81cddf905ddc47e058652750))

# [11.0.0](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.7...v11.0.0) (2022-12-05)

### Features

- esm ([#263](https://github.com/webtorrent/bittorrent-dht/issues/263)) ([232b9fd](https://github.com/webtorrent/bittorrent-dht/commit/232b9fd931c4d6b8749bfcd84b3a37d021a84b86))

### BREAKING CHANGES

- ESM only

- refactor: update import/export of source files

use esm import export
Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

- refactor: update common test file

use esm const exports and imports
Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

- chore: update import in tests

Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

- chore: update package.json for esm support

Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

- chore: update Readme esm

small fix new DHT() now new DHT
Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

- fix: node:crypto use

use valid absolute URL strings
Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

- chore: order module imports

Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>

Signed-off-by: Lakshya Singh <lakshay.singh1108@gmail.com>
Co-authored-by: Lakshya Singh <lakshay.singh1108@gmail.com>

## [10.0.7](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.6...v10.0.7) (2022-12-04)

### Reverts

- Revert "chore: switch to ESM (#248)" (#262) ([520c2de](https://github.com/webtorrent/bittorrent-dht/commit/520c2de3fc29aa892998058f08ee63be2ef1059b)), closes [#248](https://github.com/webtorrent/bittorrent-dht/issues/248) [#262](https://github.com/webtorrent/bittorrent-dht/issues/262)

## [10.0.6](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.5...v10.0.6) (2022-10-08)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.4 ([#230](https://github.com/webtorrent/bittorrent-dht/issues/230)) ([294e70d](https://github.com/webtorrent/bittorrent-dht/commit/294e70d51421e0447b676b7b5ecc214fde8c3338))
- **deps:** update dependency k-bucket to ^5.1.0 ([#231](https://github.com/webtorrent/bittorrent-dht/issues/231)) ([a952dcd](https://github.com/webtorrent/bittorrent-dht/commit/a952dcd4a34391ff1b66aee0d80c84ef4c87920b))
- **deps:** update dependency record-cache to ^1.2.0 ([#234](https://github.com/webtorrent/bittorrent-dht/issues/234)) ([adbe6ce](https://github.com/webtorrent/bittorrent-dht/commit/adbe6cecf9103115af57997ae246f3810048bc9f))

## [10.0.5](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.4...v10.0.5) (2022-10-08)

### Bug Fixes

- **deps:** update dependency k-rpc to ^5.1.0 ([#232](https://github.com/webtorrent/bittorrent-dht/issues/232)) ([4cbce4d](https://github.com/webtorrent/bittorrent-dht/commit/4cbce4d1fc2896c9e59a9c59c39a7381c659d2a8))

## [10.0.4](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.3...v10.0.4) (2022-05-14)

### Bug Fixes

- **deps:** update dependency bencode to ^2.0.3 ([fcf9245](https://github.com/webtorrent/bittorrent-dht/commit/fcf924518fe6bb1a2022f350345100c9f6b2313e))

## [10.0.3](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.2...v10.0.3) (2022-05-13)

### Bug Fixes

- **deps:** update dependency bencode to ^2.0.2 ([#229](https://github.com/webtorrent/bittorrent-dht/issues/229)) ([fbd7a46](https://github.com/webtorrent/bittorrent-dht/commit/fbd7a46d11683205529122780bdb98a182c08a43))
- **deps:** update dependency randombytes to ^2.1.0 ([#233](https://github.com/webtorrent/bittorrent-dht/issues/233)) ([31857ee](https://github.com/webtorrent/bittorrent-dht/commit/31857eeb8d78c27dc27e4579a581531e24818825))

## [10.0.2](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.1...v10.0.2) (2021-08-04)

### Bug Fixes

- **deps:** update dependency simple-sha1 to ^3.1.0 ([2f96d5e](https://github.com/webtorrent/bittorrent-dht/commit/2f96d5e03d58fceded07d0dd154767071962dc44))

## [10.0.1](https://github.com/webtorrent/bittorrent-dht/compare/v10.0.0...v10.0.1) (2021-07-14)

### Bug Fixes

- more robust query handler ([#225](https://github.com/webtorrent/bittorrent-dht/issues/225)) ([c84ef23](https://github.com/webtorrent/bittorrent-dht/commit/c84ef23365508058766072b27fdaa4c3341e8d8a))
