# @z-torrent/core

## 0.6.4

### Patch Changes

- Serve v2-only peers that request a full final block by zero-padding the response. File sizes and verified data stay unchanged.

## 0.6.3

### Patch Changes

- Keep Core in sync with Node 0.6.3. No Core API changes.

## 0.6.2

### Patch Changes

- Share a WebSocket session across complete public seeds, batch registrations and restore them after reconnecting. Keep requesting peers for magnets until the metadata arrives.

## 0.6.1

### Patch Changes

- Keep Core in sync with the Browser and Node 0.6.1 releases. No Core API changes.

## 0.6.0

### Minor Changes

- Batch v2 hash requests, streamline IndexedDB startup and adapt block requests to playback.

## 0.5.0

### Minor Changes

- Add super-seeding, partial seeding, verified piece reuse, peer priority, holepunch messages and feed metadata.

## 0.4.0

### Minor Changes

- Race TCP and µTP until a valid BitTorrent handshake. Learn peer preferences from handshake latency, transfer rates and failures, and probe an alternate transport when downloads stall.

## 0.3.0

### Minor Changes

- Consolidate the TypeScript engine into three packages. Replace standalone component imports with subpaths such as `@z-torrent/core/protocol`, `@z-torrent/node/dht` and `@z-torrent/browser/tracker`. Install `@z-torrent/node` for the create-torrent, parse-torrent and bittorrent-tracker commands. See docs/typescript-packages.md for the full migration table.

## 0.2.1

### Patch Changes

- Updated dependencies [[`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a)]:
  - @z-torrent/protocol@0.2.1
  - @z-torrent/merkle-tree@0.2.1
  - @z-torrent/parse@0.2.1
  - @z-torrent/ut-metadata@0.2.1
  - @z-torrent/ut-pex@0.2.1
  - @z-torrent/utils@0.2.1

## 0.2.0

### Patch Changes

- [#31](https://github.com/skrylnikov/z-torrent/pull/31) [`2115d8d`](https://github.com/skrylnikov/z-torrent/commit/2115d8d05193a1a9aa4c2c3d0e617804be7d6732) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Add an optional Rust engine to the Node.js client, including a lightweight native entry point, streaming reads, persistent sessions and WebRTC. Keep JavaScript as the default. Improve request scheduling, TCP transfers and handling of fragmented protocol messages and magnet links.

- Updated dependencies [[`2115d8d`](https://github.com/skrylnikov/z-torrent/commit/2115d8d05193a1a9aa4c2c3d0e617804be7d6732)]:
  - @z-torrent/protocol@0.2.0
  - @z-torrent/utils@0.2.0
  - @z-torrent/parse@0.2.0
  - @z-torrent/ut-metadata@0.2.0
  - @z-torrent/ut-pex@0.2.0
  - @z-torrent/merkle-tree@0.2.0

## 0.1.1

### Patch Changes

- [`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Fetch and verify v2 piece layers for magnets, validate hybrid file layouts and support both swarm IDs. Fix Fast cancellations, PE/MSE negotiation, private tracker failover, pending connection limits, uTP port reuse, tracker announces and HTTP byte ranges.

  Bundle standalone browser dependencies, use the native WebSocket API for tracker signaling and advertise the size of verified v2 metadata in the first extension handshake.

- Updated dependencies [[`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0), [`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0)]:
  - @z-torrent/parse@0.1.1
  - @z-torrent/merkle-tree@0.1.1
  - @z-torrent/protocol@0.1.1
  - @z-torrent/ut-metadata@0.1.1
  - @z-torrent/ut-pex@0.1.1
  - @z-torrent/utils@0.1.1

## 0.1.0

Requires Node.js 24 or newer.

### Patch Changes

- [`630fb7d`](https://github.com/skrylnikov/z-torrent/commit/630fb7d7d008518b0a4a171f26548c8f9c8a44f2) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Reuse existing torrents on duplicate adds, honor disabled DHT and peer blocklists, and restore magnet peer hints, file selection and peer discovery events.

  Load native uTP separately from the Node.js bundle and fall back to TCP when unavailable. Isolate WebSocket tracker sessions by peer ID, handle delayed WebRTC offers and answers, and use the browser-compatible SHA-256 algorithm name for v2 metadata.

  Preserve the requested pieces after a partial deselection, honor metadata cancellation during verification, propagate UDP tracker errors and support Node.js HTTP agents for tracker requests.

- Updated dependencies [[`630fb7d`](https://github.com/skrylnikov/z-torrent/commit/630fb7d7d008518b0a4a171f26548c8f9c8a44f2)]:
  - @z-torrent/ut-metadata@0.1.0
  - @z-torrent/protocol@0.1.0
  - @z-torrent/parse@0.1.0
  - @z-torrent/merkle-tree@0.1.0
  - @z-torrent/ut-pex@0.1.0
  - @z-torrent/utils@0.1.0

## 0.0.16

### Patch Changes

- [#28](https://github.com/skrylnikov/z-torrent/pull/28) [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Introduce the `ZTManifest` shape (site metadata, static vs SPA mode, routing, redirects, headers, optional framework hints) and export it from the package entry so tooling and hosts can share one schema.

  Extend `ServerBase` and related types (`ServerOptions`, `ClientWithTorrents`, file metadata) so torrent HTTP serving can treat portal-hosted payloads consistently across runtimes. Adjust `File` / peer-facing pieces where needed for the hosting path. Add coverage in tests for the server hosting flow.

- Updated dependencies [[`a5c4547`](https://github.com/skrylnikov/z-torrent/commit/a5c45475dc9fa0f0019390a020008039e3f86c4c), [`3748a93`](https://github.com/skrylnikov/z-torrent/commit/3748a930b8c875494c3d901cf2ae4bec51929757)]:
  - @z-torrent/utils@0.0.16
  - @z-torrent/ut-pex@0.0.16
  - @z-torrent/protocol@0.0.16
  - @z-torrent/parse@0.0.16
  - @z-torrent/merkle-tree@0.0.16
  - @z-torrent/ut-metadata@0.0.16

## 0.0.15

### Patch Changes

- Updated dependencies []:
  - @z-torrent/protocol@0.0.15
  - @z-torrent/parse@0.0.15
  - @z-torrent/merkle-tree@0.0.15
  - @z-torrent/ut-metadata@0.0.15
  - @z-torrent/ut-pex@0.0.15
  - @z-torrent/utils@0.0.15

## 0.0.14

### Patch Changes

- [#25](https://github.com/skrylnikov/z-torrent/pull/25) [`e8fbe6e`](https://github.com/skrylnikov/z-torrent/commit/e8fbe6ec0c05e9512f07386c6d0434fdde39ca73) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Add ICE restart on connection failure for WebRTC peers. When `iceConnectionState` transitions to `'failed'`, attempt `restartIce()` before destroying the peer. This improves connection reliability especially in Firefox which is more aggressive about declaring ICE failure.

- Updated dependencies []:
  - @z-torrent/protocol@0.0.14
  - @z-torrent/parse@0.0.14
  - @z-torrent/merkle-tree@0.0.14
  - @z-torrent/ut-metadata@0.0.14
  - @z-torrent/ut-pex@0.0.14
  - @z-torrent/utils@0.0.14

## 0.0.13

### Patch Changes

- [#23](https://github.com/skrylnikov/z-torrent/pull/23) [`8aebfc5`](https://github.com/skrylnikov/z-torrent/commit/8aebfc5e68a32429755a1b5f8d910f5013c4502f) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Fix browser streaming throughput (“pipeline starvation”):

  - Call `#update()` after piece selections are inserted (`#select`) so `selectStreamPieces` / `FileIterator` immediately resumes downloads when the prefetch loop had stalled.
  - Call `#update()` from `critical()` so prioritized pieces start fetching right away.
  - Fill each wire’s block pipeline in one `#update()` pass by looping `#updateWireWrapper()` until no wire can enqueue another request (fair round-robin preserved).
  - Use a shorter `requestIdleCallback` timeout (50ms) on browser platforms so refills are less delayed under main-thread load.

- Updated dependencies []:
  - @z-torrent/protocol@0.0.13
  - @z-torrent/parse@0.0.13
  - @z-torrent/merkle-tree@0.0.13
  - @z-torrent/ut-metadata@0.0.13
  - @z-torrent/ut-pex@0.0.13
  - @z-torrent/utils@0.0.13

## 0.0.12

### Patch Changes

- [`524498f`](https://github.com/skrylnikov/z-torrent/commit/524498ff7dd37ae04ed16a73d6d38edd76efc1c8) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Stricter typing for `ZTorrentCore` and related APIs: add `client-types.ts` with `TorrentDestroyOpts`, `TrackerOpts` (aligned with `@z-torrent/tracker` client options), `TrackerAnnounceOpts`, and `TrackerProxyOpts`. Add `TorrentId` for `get` / `add` / `remove`. Replace `unknown` on `tracker`, `blocklist`, `blocked`, `createServer` return type, and destroy/remove options. Type `PlatformAdapter.loadIPSet` with `IPSet` / `IPInput`; add `DHTInstance.once('error')` overload and typed `removeTorrentRoutingTable`; extend `ZTorrentClient` with `blocked`, `dht`, and `tracker`. `Torrent.destroy` accepts `TorrentDestroyOpts`, `Error`, or a callback; discovery startup uses typed `TrackerOpts` without `as any`. Export the new types from `@z-torrent/core`.

- Updated dependencies [[`524498f`](https://github.com/skrylnikov/z-torrent/commit/524498ff7dd37ae04ed16a73d6d38edd76efc1c8)]:
  - @z-torrent/parse@0.0.12
  - @z-torrent/merkle-tree@0.0.12
  - @z-torrent/ut-metadata@0.0.12
  - @z-torrent/protocol@0.0.12
  - @z-torrent/ut-pex@0.0.12
  - @z-torrent/utils@0.0.12

## 0.0.11

### Patch Changes

- Updated dependencies []:
  - @z-torrent/protocol@0.0.11
  - @z-torrent/parse@0.0.11
  - @z-torrent/merkle-tree@0.0.11
  - @z-torrent/ut-metadata@0.0.11
  - @z-torrent/ut-pex@0.0.11
  - @z-torrent/utils@0.0.11

## 0.0.10

### Patch Changes

- [`f50e9c1`](https://github.com/skrylnikov/z-torrent/commit/f50e9c1961d06ff0cbf1ab9d9a6d6b4809e7d75d) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix publish

- Updated dependencies [[`f50e9c1`](https://github.com/skrylnikov/z-torrent/commit/f50e9c1961d06ff0cbf1ab9d9a6d6b4809e7d75d)]:
  - @z-torrent/merkle-tree@0.0.10
  - @z-torrent/parse@0.0.10
  - @z-torrent/protocol@0.0.10
  - @z-torrent/ut-metadata@0.0.10
  - @z-torrent/ut-pex@0.0.10
  - @z-torrent/utils@0.0.10

## 0.0.9

### Patch Changes

- [#18](https://github.com/skrylnikov/z-torrent/pull/18) [`a37dc01`](https://github.com/skrylnikov/z-torrent/commit/a37dc0188fca05a0c4ed9c9006a904cb6c166628) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Fix incorrect `Content-Type` for media in the browser (e.g. Matroska `.mkv`) when `mime/lite` omits `video/x-*` types, which previously fell through to `application/octet-stream` and broke `<video>` with `X-Content-Type-Options: nosniff`.

  - **@z-torrent/utils:** Add `@z-torrent/utils/streaming-mime` (`resolveTorrentFileMime`, `normalizeSwResponseContentType`, `streamingMimeFromFileName`) with tests.
  - **@z-torrent/core:** Set `File.type` via `resolveTorrentFileMime` on top of `mime/lite`.
  - **@z-torrent/browser:** Service worker normalizes `Content-Type` from the request URL path when the header is missing, empty, or `application/octet-stream`, including for streaming responses; bundle the utils module in `sw.min.js`; README note on MIME and `<video>`.

- Updated dependencies [[`a37dc01`](https://github.com/skrylnikov/z-torrent/commit/a37dc0188fca05a0c4ed9c9006a904cb6c166628)]:
  - @z-torrent/utils@0.0.9
  - @z-torrent/ut-pex@0.0.9
  - @z-torrent/protocol@0.0.9
  - @z-torrent/parse@0.0.9
  - @z-torrent/merkle-tree@0.0.9
  - @z-torrent/ut-metadata@0.0.9

## 0.0.8

### Patch Changes

- [#16](https://github.com/skrylnikov/z-torrent/pull/16) [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - **@z-torrent/core**

  - Prefer npm typings: add `@types/debug`, `@types/escape-html`, `@types/mime`, `@types/range-parser`, `@types/streamx`, `@types/unordered-array-remove`; shrink `types/shims.d.ts` to modules without usable `@types` (incl. `run-parallel` / `run-parallel-limit` — DT signatures don’t match this codebase).
  - Remove `cross-fetch-ponyfill`; use global `fetch` (Node ≥18 / DOM `lib`).
  - Add `src/lib/streamx-pipeline.ts` — runtime `streamx` exports `pipeline`, but `@types/streamx` does not declare it.
  - Correct `speed-limiter` shim: `throttle()` returns a `Transform` for `pipeline()`.
  - Type fixes around protocol `Wire` vs strict `@types/streamx` stream events (`webconn`, `rarity-map`, `peer`); remove unused private `#hasStartupBitfield`.

  **Dependencies**

  - Bump `bitfield` to `^5.0.1` in `@z-torrent/core`, `@z-torrent/protocol`, and `@z-torrent/ut-metadata`.

  **Repo hygiene**

  - Delete root `types/cross-fetch-ponyfill.d.ts`.
  - **@z-torrent/dht**: `parseIp` — avoid useless final `offset++` (eslint `no-useless-assignment`).
  - **@z-torrent/tracker**: drop redundant `try/catch` rethrow in tests (eslint `no-useless-catch`).

- [#16](https://github.com/skrylnikov/z-torrent/pull/16) [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - **Breaking (client API)**

  - Rename exports: `WebTorrent` → `ZTorrent` (`@z-torrent/node`, `@z-torrent/browser`), `WebTorrentCore` → `ZTorrentCore`, `WebTorrentCoreOpts` → `ZTorrentCoreOpts`, `WebTorrentClient` → `ZTorrentClient` (`@z-torrent/core`). No `WebTorrent` compatibility alias.
  - Migration: `import { ZTorrent } from '@z-torrent/node'` / `'@z-torrent/browser'`; from core, `ZTorrentCore` and type `ZTorrentClient`.

  **Behaviour notes**

  - Default BitTorrent peer-id prefix remains `-WW…`; `bittorrent-peerid` may still label peers as **WebTorrent** in tracker stats until the prefix is changed deliberately.

  **Housekeeping**

  - Removed per-file `/*! … MIT … */` (and similar) banners from package sources; full license text remains in each package `LICENSE`.
  - CLI `createdBy` default in `@z-torrent/create`, npm descriptions for tracker/discovery, docs/README examples, tests, and `@z-torrent/node` uTP warning string updated for Z-Torrent branding where they referred to the client class or product UA.

- [#16](https://github.com/skrylnikov/z-torrent/pull/16) [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - **Debug namespaces**

  - All `debug` logger namespaces now use `@z-torrent/<package>:<scope>` (aligned with workspace package names).
  - **Breaking for debugging only:** previous `DEBUG` values (`webtorrent*`, `bittorrent-*`, `torrent-discovery`, `ut_metadata`, etc.) no longer match. Use e.g. `DEBUG=@z-torrent/core:*`, `DEBUG=@z-torrent/protocol:wire`, or `DEBUG=@z-torrent/*`.

  **Docs**

  - Root [README.md](README.md) and [AGENTS.md](AGENTS.md) updated with the new convention and examples.

- Updated dependencies [[`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c), [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c), [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c)]:
  - @z-torrent/merkle-tree@0.0.8
  - @z-torrent/parse@0.0.8
  - @z-torrent/protocol@0.0.8
  - @z-torrent/utils@0.0.8
  - @z-torrent/ut-metadata@0.0.8
  - @z-torrent/ut-pex@0.0.8

## 0.0.7

### Patch Changes

- [#14](https://github.com/skrylnikov/z-torrent/pull/14) [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Use `@z-torrent/merkle-tree` for piece subtree roots; pass truncated `infoHashV2` into discovery; pass `infoHashV2` into `ut_metadata` for hybrid torrents.

- Updated dependencies [[`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b), [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b), [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b), [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b), [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b)]:
  - @z-torrent/merkle-tree@0.0.7
  - @z-torrent/parse@0.0.7
  - @z-torrent/protocol@0.0.7
  - @z-torrent/ut-metadata@0.0.7
  - @z-torrent/ut-pex@0.0.7
  - @z-torrent/utils@0.0.7

## 0.0.6

### Patch Changes

- [#9](https://github.com/skrylnikov/z-torrent/pull/9) [`1cd075b`](https://github.com/skrylnikov/z-torrent/commit/1cd075b90b4019113a7264ef39e7122fc7b730f7) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refactor ut-pex package:

  - Switch from default export to named export (`UtPex`)
  - Use ECMAScript private fields (`#field`) instead of `private _field`
  - Use `Uint8Array` instead of `Buffer` for cross-platform compatibility
  - Extract types to separate `types.ts` file
  - Export type definitions (`PEXFlags`, `DecodedPEXFlags`, `PEXMessage`, `Wire`, `PeerEntry`)
  - Update README documentation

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

- Updated dependencies [[`1cd075b`](https://github.com/skrylnikov/z-torrent/commit/1cd075b90b4019113a7264ef39e7122fc7b730f7), [`5187a98`](https://github.com/skrylnikov/z-torrent/commit/5187a98f4e6c26828340ff8b0fb82e1ecb1698f5), [`e4f99ec`](https://github.com/skrylnikov/z-torrent/commit/e4f99ec801589e1186c0b33fe57432666d9d938c), [`e84ff59`](https://github.com/skrylnikov/z-torrent/commit/e84ff596f40550a02e7b3fdf5bb3445bdbe1c066)]:
  - @z-torrent/ut-pex@0.0.6
  - @z-torrent/ut-metadata@0.0.6
  - @z-torrent/protocol@0.0.6
  - @z-torrent/parse@0.0.6
  - @z-torrent/utils@0.0.6

## 0.0.5

### Patch Changes

- [#7](https://github.com/skrylnikov/z-torrent/pull/7) [`2973e65`](https://github.com/skrylnikov/z-torrent/commit/2973e650b85b72725386a83ac5331f8d429e4117) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix release workflow

- Updated dependencies [[`2973e65`](https://github.com/skrylnikov/z-torrent/commit/2973e650b85b72725386a83ac5331f8d429e4117)]:
  - @z-torrent/parse@0.0.5
  - @z-torrent/protocol@0.0.5
  - @z-torrent/ut-metadata@0.0.5
  - @z-torrent/ut-pex@0.0.5
  - @z-torrent/utils@0.0.5

## 0.0.4

### Patch Changes

- [#5](https://github.com/skrylnikov/z-torrent/pull/5) [`e0e83e3`](https://github.com/skrylnikov/z-torrent/commit/e0e83e3eb2155e440a12ae9cf80b350c08a5a231) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix release workflow

- Updated dependencies [[`e0e83e3`](https://github.com/skrylnikov/z-torrent/commit/e0e83e3eb2155e440a12ae9cf80b350c08a5a231)]:
  - @z-torrent/parse@0.0.4
  - @z-torrent/protocol@0.0.4
  - @z-torrent/ut-metadata@0.0.4
  - @z-torrent/ut-pex@0.0.4
  - @z-torrent/utils@0.0.4

## 0.0.3

### Patch Changes

- [#3](https://github.com/skrylnikov/z-torrent/pull/3) [`9ac5074`](https://github.com/skrylnikov/z-torrent/commit/9ac5074d5623ee527225f0ec96cd1f4a20d32d9c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix deploy to npm

- Updated dependencies [[`9ac5074`](https://github.com/skrylnikov/z-torrent/commit/9ac5074d5623ee527225f0ec96cd1f4a20d32d9c)]:
  - @z-torrent/parse@0.0.3
  - @z-torrent/protocol@0.0.3
  - @z-torrent/ut-metadata@0.0.3
  - @z-torrent/ut-pex@0.0.3
  - @z-torrent/utils@0.0.3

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

- Updated dependencies [[`2955737`](https://github.com/skrylnikov/z-torrent/commit/2955737ff54a17984d6a1e96f2f69dceef3909d8)]:
  - @z-torrent/ut-metadata@0.0.2
  - @z-torrent/protocol@0.0.2
  - @z-torrent/ut-pex@0.0.2
  - @z-torrent/parse@0.0.2
  - @z-torrent/utils@0.0.2
