## [4.0.3](https://github.com/webtorrent/ut_metadata/compare/v4.0.2...v4.0.3) (2023-08-10)

## 0.2.1

### Patch Changes

- [`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refresh engine setup and streaming documentation, correct Z-Torrent author metadata and include package MIT notices with original credits.

## 0.2.0

## 0.1.1

## 0.1.0

Requires Node.js 24 or newer.

### Patch Changes

- [`630fb7d`](https://github.com/skrylnikov/z-torrent/commit/630fb7d7d008518b0a4a171f26548c8f9c8a44f2) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Reuse existing torrents on duplicate adds, honor disabled DHT and peer blocklists, and restore magnet peer hints, file selection and peer discovery events.

  Load native uTP separately from the Node.js bundle and fall back to TCP when unavailable. Isolate WebSocket tracker sessions by peer ID, handle delayed WebRTC offers and answers, and use the browser-compatible SHA-256 algorithm name for v2 metadata.

  Preserve the requested pieces after a partial deselection, honor metadata cancellation during verification, propagate UDP tracker errors and support Node.js HTTP agents for tracker requests.

## 0.0.16

## 0.0.15

## 0.0.14

## 0.0.13

## 0.0.12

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

- [#14](https://github.com/skrylnikov/z-torrent/pull/14) [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Add `infoHashV2` option for metadata exchange on hybrid torrents.

## 0.0.6

### Patch Changes

- [#11](https://github.com/skrylnikov/z-torrent/pull/11) [`5187a98`](https://github.com/skrylnikov/z-torrent/commit/5187a98f4e6c26828340ff8b0fb82e1ecb1698f5) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refactor ut-metadata package:
  - Upgrade bitfield from v4 to v5
  - Use ECMAScript private fields (`#field`) instead of `private _field`
  - Switch from default export to named exports (`UtMetadata`, `createUtMetadata`)
  - Fix TypeScript type errors, use `Uint8Array` instead of `Buffer`
  - Update tests to use named imports and correct event types (handshake emits hex strings)
  - Update README documentation to clarify that `createUtMetadata` is a factory function
  - Update import in `@z-torrent/core` to use named export `createUtMetadata`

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

- **deps:** update dependency bencode to v4 ([#103](https://github.com/webtorrent/ut_metadata/issues/103)) ([a5ddef3](https://github.com/webtorrent/ut_metadata/commit/a5ddef33b3147bbb2d27ab9c9d51aba93828bfc3))

## [4.0.2](https://github.com/webtorrent/ut_metadata/compare/v4.0.1...v4.0.2) (2022-12-18)

### Bug Fixes

- **deps:** update dependency bittorrent-protocol to v4.1.0 ([#85](https://github.com/webtorrent/ut_metadata/issues/85)) ([dcefd4e](https://github.com/webtorrent/ut_metadata/commit/dcefd4eb691324499743d418bf284e5b4c611d37))

### Performance Improvements

- drop rusha, buffer ([#79](https://github.com/webtorrent/ut_metadata/issues/79)) [skip ci] ([92ab67a](https://github.com/webtorrent/ut_metadata/commit/92ab67a715065716710aad59e3a9525589d1a426))

## [4.0.1](https://github.com/webtorrent/ut_metadata/compare/v4.0.0...v4.0.1) (2022-12-06)

### Bug Fixes

- **deps:** update dependency bencode to v3 ([#82](https://github.com/webtorrent/ut_metadata/issues/82)) ([7857d8e](https://github.com/webtorrent/ut_metadata/commit/7857d8ed9411f4de00291169fd6e291a380ece7a))

# [4.0.0](https://github.com/webtorrent/ut_metadata/compare/v3.5.2...v4.0.0) (2022-12-06)

### Features

- esm ([#80](https://github.com/webtorrent/ut_metadata/issues/80)) ([022307e](https://github.com/webtorrent/ut_metadata/commit/022307e09d6a9bc3d2f6b375a414dc0058443295))

### BREAKING CHANGES

- ESM only
