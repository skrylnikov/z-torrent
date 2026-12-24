## [11.0.19](https://github.com/webtorrent/torrent-discovery/compare/v11.0.18...v11.0.19) (2025-09-14)

## 0.2.1

### Patch Changes

- [`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Refresh engine setup and streaming documentation, correct Z-Torrent author metadata and include package MIT notices with original credits.

- Updated dependencies [[`0cc2edc`](https://github.com/skrylnikov/z-torrent/commit/0cc2edca5ce1fba75da87620e14b671a493bc92a)]:
  - @z-torrent/dht@0.2.1
  - @z-torrent/lsd@0.2.1
  - @z-torrent/tracker@0.2.1

## 0.2.0

### Patch Changes

- Updated dependencies []:
  - @z-torrent/tracker@0.2.0
  - @z-torrent/dht@0.2.0
  - @z-torrent/lsd@0.2.0

## 0.1.1

### Patch Changes

- [`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Fetch and verify v2 piece layers for magnets, validate hybrid file layouts and support both swarm IDs. Fix Fast cancellations, PE/MSE negotiation, private tracker failover, pending connection limits, uTP port reuse, tracker announces and HTTP byte ranges.

  Bundle standalone browser dependencies, use the native WebSocket API for tracker signaling and advertise the size of verified v2 metadata in the first extension handshake.

- Updated dependencies [[`9b434c8`](https://github.com/skrylnikov/z-torrent/commit/9b434c86f60b540e41c2606e206272e1ec4691f0)]:
  - @z-torrent/tracker@0.1.1
  - @z-torrent/dht@0.1.1
  - @z-torrent/lsd@0.1.1

## 0.1.0

Requires Node.js 24 or newer.

### Patch Changes

- Updated dependencies [[`630fb7d`](https://github.com/skrylnikov/z-torrent/commit/630fb7d7d008518b0a4a171f26548c8f9c8a44f2)]:
  - @z-torrent/tracker@0.1.0
  - @z-torrent/dht@0.1.0
  - @z-torrent/lsd@0.1.0

## 0.0.16

### Patch Changes

- Updated dependencies []:
  - @z-torrent/dht@0.0.16
  - @z-torrent/tracker@0.0.16
  - @z-torrent/lsd@0.0.16

## 0.0.15

### Patch Changes

- Updated dependencies [[`7fa312a`](https://github.com/skrylnikov/z-torrent/commit/7fa312ad64d338d2506729f23629ef13d9ae43f3)]:
  - @z-torrent/tracker@0.0.15
  - @z-torrent/dht@0.0.15
  - @z-torrent/lsd@0.0.15

## 0.0.14

### Patch Changes

- Updated dependencies [[`e8fbe6e`](https://github.com/skrylnikov/z-torrent/commit/e8fbe6ec0c05e9512f07386c6d0434fdde39ca73)]:
  - @z-torrent/tracker@0.0.14
  - @z-torrent/dht@0.0.14
  - @z-torrent/lsd@0.0.14

## 0.0.13

### Patch Changes

- Updated dependencies []:
  - @z-torrent/dht@0.0.13
  - @z-torrent/tracker@0.0.13
  - @z-torrent/lsd@0.0.13

## 0.0.12

### Patch Changes

- Updated dependencies [[`524498f`](https://github.com/skrylnikov/z-torrent/commit/524498ff7dd37ae04ed16a73d6d38edd76efc1c8)]:
  - @z-torrent/dht@0.0.12
  - @z-torrent/tracker@0.0.12
  - @z-torrent/lsd@0.0.12

## 0.0.11

### Patch Changes

- Updated dependencies []:
  - @z-torrent/dht@0.0.11
  - @z-torrent/tracker@0.0.11
  - @z-torrent/lsd@0.0.11

## 0.0.10

### Patch Changes

- [`f50e9c1`](https://github.com/skrylnikov/z-torrent/commit/f50e9c1961d06ff0cbf1ab9d9a6d6b4809e7d75d) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix publish

- Updated dependencies [[`f50e9c1`](https://github.com/skrylnikov/z-torrent/commit/f50e9c1961d06ff0cbf1ab9d9a6d6b4809e7d75d)]:
  - @z-torrent/dht@0.0.10
  - @z-torrent/lsd@0.0.10
  - @z-torrent/tracker@0.0.10

## 0.0.9

### Patch Changes

- Updated dependencies []:
  - @z-torrent/dht@0.0.9
  - @z-torrent/tracker@0.0.9
  - @z-torrent/lsd@0.0.9

## 0.0.8

### Patch Changes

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

- Updated dependencies [[`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c), [`26ef5a0`](https://github.com/skrylnikov/z-torrent/commit/26ef5a081869b1130406a730db5ec088841aa06c)]:
  - @z-torrent/tracker@0.0.8
  - @z-torrent/dht@0.0.8
  - @z-torrent/lsd@0.0.8

## 0.0.7

### Patch Changes

- [#14](https://github.com/skrylnikov/z-torrent/pull/14) [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b) Thanks [@skrylnikov](https://github.com/skrylnikov)! - Support truncated v2 info hash in peer discovery and announces for hybrid BitTorrent v2 torrents.

- Updated dependencies [[`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b), [`8f99be2`](https://github.com/skrylnikov/z-torrent/commit/8f99be201a66830089f502ef2746bbd160d6907b)]:
  - @z-torrent/dht@0.0.7
  - @z-torrent/tracker@0.0.7
  - @z-torrent/lsd@0.0.7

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

- Updated dependencies [[`e4f99ec`](https://github.com/skrylnikov/z-torrent/commit/e4f99ec801589e1186c0b33fe57432666d9d938c)]:
  - @z-torrent/tracker@0.0.6
  - @z-torrent/dht@0.0.6
  - @z-torrent/lsd@0.0.6

## 0.0.5

### Patch Changes

- [#7](https://github.com/skrylnikov/z-torrent/pull/7) [`2973e65`](https://github.com/skrylnikov/z-torrent/commit/2973e650b85b72725386a83ac5331f8d429e4117) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix release workflow

- Updated dependencies [[`2973e65`](https://github.com/skrylnikov/z-torrent/commit/2973e650b85b72725386a83ac5331f8d429e4117)]:
  - @z-torrent/dht@0.0.5
  - @z-torrent/lsd@0.0.5
  - @z-torrent/tracker@0.0.5

## 0.0.4

### Patch Changes

- [#5](https://github.com/skrylnikov/z-torrent/pull/5) [`e0e83e3`](https://github.com/skrylnikov/z-torrent/commit/e0e83e3eb2155e440a12ae9cf80b350c08a5a231) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix release workflow

- Updated dependencies [[`e0e83e3`](https://github.com/skrylnikov/z-torrent/commit/e0e83e3eb2155e440a12ae9cf80b350c08a5a231)]:
  - @z-torrent/dht@0.0.4
  - @z-torrent/lsd@0.0.4
  - @z-torrent/tracker@0.0.4

## 0.0.3

### Patch Changes

- [#3](https://github.com/skrylnikov/z-torrent/pull/3) [`9ac5074`](https://github.com/skrylnikov/z-torrent/commit/9ac5074d5623ee527225f0ec96cd1f4a20d32d9c) Thanks [@skrylnikov](https://github.com/skrylnikov)! - fix deploy to npm

- Updated dependencies [[`9ac5074`](https://github.com/skrylnikov/z-torrent/commit/9ac5074d5623ee527225f0ec96cd1f4a20d32d9c)]:
  - @z-torrent/dht@0.0.3
  - @z-torrent/lsd@0.0.3
  - @z-torrent/tracker@0.0.3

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
  - @z-torrent/tracker@0.0.2
  - @z-torrent/dht@0.0.2
  - @z-torrent/lsd@0.0.2

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.11 ([#163](https://github.com/webtorrent/torrent-discovery/issues/163)) ([eb00eb4](https://github.com/webtorrent/torrent-discovery/commit/eb00eb4187f0046b6419db8c1855e4d85d285bd4))
- **deps:** update dependency debug to ^4.4.3 ([#164](https://github.com/webtorrent/torrent-discovery/issues/164)) ([b762731](https://github.com/webtorrent/torrent-discovery/commit/b762731640e0ce11f374b1be8578557f4c64ec49))

## [11.0.18](https://github.com/webtorrent/torrent-discovery/compare/v11.0.17...v11.0.18) (2025-09-07)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.2.2 ([#161](https://github.com/webtorrent/torrent-discovery/issues/161)) ([12f298c](https://github.com/webtorrent/torrent-discovery/commit/12f298c52b7cc89ab907c35817e262560ad490ca))

## [11.0.17](https://github.com/webtorrent/torrent-discovery/compare/v11.0.16...v11.0.17) (2025-05-14)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.10 ([#156](https://github.com/webtorrent/torrent-discovery/issues/156)) ([4726304](https://github.com/webtorrent/torrent-discovery/commit/47263041d06ce40564dbffa67fdf83bf37290241))
- **deps:** update dependency debug to ^4.4.1 ([#157](https://github.com/webtorrent/torrent-discovery/issues/157)) ([2867dbc](https://github.com/webtorrent/torrent-discovery/commit/2867dbcd59423b5ace8472454e272057d12024db))

## [11.0.16](https://github.com/webtorrent/torrent-discovery/compare/v11.0.15...v11.0.16) (2025-04-18)

### Bug Fixes

- disable the entirety of bittorrent-dht, rather than just the client, due to esm.sh build issues. ([#155](https://github.com/webtorrent/torrent-discovery/issues/155)) ([83d0e5e](https://github.com/webtorrent/torrent-discovery/commit/83d0e5e310b0962f81eb3c66ec92026da7355a86))

## [11.0.15](https://github.com/webtorrent/torrent-discovery/compare/v11.0.14...v11.0.15) (2025-01-20)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.2.1 ([#154](https://github.com/webtorrent/torrent-discovery/issues/154)) ([2844366](https://github.com/webtorrent/torrent-discovery/commit/2844366f1b69b1973449fbaf7d488b1f3bbb4d41))

## [11.0.14](https://github.com/webtorrent/torrent-discovery/compare/v11.0.13...v11.0.14) (2024-12-28)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.2.0 ([#153](https://github.com/webtorrent/torrent-discovery/issues/153)) ([cf09b4d](https://github.com/webtorrent/torrent-discovery/commit/cf09b4d5c0d2988996cd3e756988c0b3794906ab))

## [11.0.13](https://github.com/webtorrent/torrent-discovery/compare/v11.0.12...v11.0.13) (2024-12-07)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.9 ([#152](https://github.com/webtorrent/torrent-discovery/issues/152)) ([8a5f2f1](https://github.com/webtorrent/torrent-discovery/commit/8a5f2f14cc2b588614ad3f60f9b0fdc9577d1230))

## [11.0.12](https://github.com/webtorrent/torrent-discovery/compare/v11.0.11...v11.0.12) (2024-12-07)

### Bug Fixes

- **deps:** update dependency debug to ^4.4.0 ([#151](https://github.com/webtorrent/torrent-discovery/issues/151)) ([232eec2](https://github.com/webtorrent/torrent-discovery/commit/232eec27fad12e59dadc24ddb1a1dde8f8541756))

## [11.0.11](https://github.com/webtorrent/torrent-discovery/compare/v11.0.10...v11.0.11) (2024-09-07)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.8 ([0f684a2](https://github.com/webtorrent/torrent-discovery/commit/0f684a211de99272ac4529bc0c316a800d46518b))

## [11.0.10](https://github.com/webtorrent/torrent-discovery/compare/v11.0.9...v11.0.10) (2024-09-07)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.7 ([8a02f93](https://github.com/webtorrent/torrent-discovery/commit/8a02f938e3e8b6e5f151ced8e741043e20e981d3))

## [11.0.9](https://github.com/webtorrent/torrent-discovery/compare/v11.0.8...v11.0.9) (2024-08-13)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.1.2 ([4c099ba](https://github.com/webtorrent/torrent-discovery/commit/4c099bab5e140ad0140fc9e3d8d442c9080dbafd))

## [11.0.8](https://github.com/webtorrent/torrent-discovery/compare/v11.0.7...v11.0.8) (2024-07-28)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.7 ([6dfbcf2](https://github.com/webtorrent/torrent-discovery/commit/6dfbcf2cc94e8371ce19528f2e441488a7404ef5))
- **deps:** update dependency debug to ^4.3.6 ([3fe76b1](https://github.com/webtorrent/torrent-discovery/commit/3fe76b1a59ff3d348765938ab5947ded1889f049))

## [11.0.7](https://github.com/webtorrent/torrent-discovery/compare/v11.0.6...v11.0.7) (2024-07-09)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.1.1 ([028dad3](https://github.com/webtorrent/torrent-discovery/commit/028dad35f0a59c4d703a80ae89acde269d47a854))

## [11.0.6](https://github.com/webtorrent/torrent-discovery/compare/v11.0.5...v11.0.6) (2024-06-02)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.6 ([4bee4e8](https://github.com/webtorrent/torrent-discovery/commit/4bee4e8e4a7d30aa4ec82460b5ad1eaf2369929a))

## [11.0.5](https://github.com/webtorrent/torrent-discovery/compare/v11.0.4...v11.0.5) (2024-06-01)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.5 ([0e78590](https://github.com/webtorrent/torrent-discovery/commit/0e78590049ba6ae1bf1088ab7574158e385291cf))

## [11.0.4](https://github.com/webtorrent/torrent-discovery/compare/v11.0.3...v11.0.4) (2024-05-22)

### Bug Fixes

- bump bittorrent-tracker ([#137](https://github.com/webtorrent/torrent-discovery/issues/137)) ([ddfc205](https://github.com/webtorrent/torrent-discovery/commit/ddfc205cdc36b7cfacf308bbb89e59eac8abae04))

## [11.0.3](https://github.com/webtorrent/torrent-discovery/compare/v11.0.2...v11.0.3) (2024-05-22)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.1.0 ([3fb4159](https://github.com/webtorrent/torrent-discovery/commit/3fb4159b5b79b0c32cd77574357dc6453009f997))

## [11.0.2](https://github.com/webtorrent/torrent-discovery/compare/v11.0.1...v11.0.2) (2024-03-12)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.0.2 ([7ac5075](https://github.com/webtorrent/torrent-discovery/commit/7ac5075267b1d46f106bf41616a9ae9c23e2c361))

## [11.0.1](https://github.com/webtorrent/torrent-discovery/compare/v11.0.0...v11.0.1) (2024-01-16)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^11.0.1 ([8bfc2e3](https://github.com/webtorrent/torrent-discovery/commit/8bfc2e34575a81b92a6b64b22a98e85da88e400d))

# [11.0.0](https://github.com/webtorrent/torrent-discovery/compare/v10.0.16...v11.0.0) (2023-11-09)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to v11 ([#130](https://github.com/webtorrent/torrent-discovery/issues/130)) ([fde59c0](https://github.com/webtorrent/torrent-discovery/commit/fde59c0526c473d0408e965401366eeb54653395))

### BREAKING CHANGES

- **deps:** CHANGE
  Co-authored-by: renovate[bot] <29139614+renovate[bot]@users.noreply.github.com>

## [10.0.16](https://github.com/webtorrent/torrent-discovery/compare/v10.0.15...v10.0.16) (2023-08-10)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.5 ([d653bbe](https://github.com/webtorrent/torrent-discovery/commit/d653bbe618ad719d663d6928eaf43ec3bcb29ece))

## [10.0.15](https://github.com/webtorrent/torrent-discovery/compare/v10.0.14...v10.0.15) (2023-08-09)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.12 ([44acc2c](https://github.com/webtorrent/torrent-discovery/commit/44acc2c025613e70b97540a81cb056ec43bf4585))

## [10.0.14](https://github.com/webtorrent/torrent-discovery/compare/v10.0.13...v10.0.14) (2023-08-01)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.11 ([945af20](https://github.com/webtorrent/torrent-discovery/commit/945af20fae2a1e441d74f7fdba57bac1f91fe055))

## [10.0.13](https://github.com/webtorrent/torrent-discovery/compare/v10.0.12...v10.0.13) (2023-06-16)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.10 ([#110](https://github.com/webtorrent/torrent-discovery/issues/110)) ([34beb96](https://github.com/webtorrent/torrent-discovery/commit/34beb967b7a988facb263b11ac86918623f009e6))

## [10.0.12](https://github.com/webtorrent/torrent-discovery/compare/v10.0.11...v10.0.12) (2023-06-16)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.9 ([#109](https://github.com/webtorrent/torrent-discovery/issues/109)) ([ea3fe42](https://github.com/webtorrent/torrent-discovery/commit/ea3fe42360cf6c30d3f5a5f7ab1cfc35674d6bea))

## [10.0.11](https://github.com/webtorrent/torrent-discovery/compare/v10.0.10...v10.0.11) (2023-06-07)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.8 ([#108](https://github.com/webtorrent/torrent-discovery/issues/108)) ([9b915d8](https://github.com/webtorrent/torrent-discovery/commit/9b915d85f09f23929ee43b95cc96a1c2a50619b8))

## [10.0.10](https://github.com/webtorrent/torrent-discovery/compare/v10.0.9...v10.0.10) (2023-06-05)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.7 ([#107](https://github.com/webtorrent/torrent-discovery/issues/107)) ([97a274b](https://github.com/webtorrent/torrent-discovery/commit/97a274bb914cf11223bea8fe4886c301955dc126))

## [10.0.9](https://github.com/webtorrent/torrent-discovery/compare/v10.0.8...v10.0.9) (2023-05-27)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.6 ([e65efce](https://github.com/webtorrent/torrent-discovery/commit/e65efcec6963ea9494c4ff0e650e5bc85cd46baf))

## [10.0.8](https://github.com/webtorrent/torrent-discovery/compare/v10.0.7...v10.0.8) (2023-05-26)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.4 ([697e643](https://github.com/webtorrent/torrent-discovery/commit/697e6432b5e889218d41be1925b18365bed456a7))

## [10.0.7](https://github.com/webtorrent/torrent-discovery/compare/v10.0.6...v10.0.7) (2023-05-25)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.3 ([ae9511a](https://github.com/webtorrent/torrent-discovery/commit/ae9511adc3151f60ad3281044eb2b68f99fc850b))

## [10.0.6](https://github.com/webtorrent/torrent-discovery/compare/v10.0.5...v10.0.6) (2023-02-01)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^10.0.2 ([#99](https://github.com/webtorrent/torrent-discovery/issues/99)) ([114d08e](https://github.com/webtorrent/torrent-discovery/commit/114d08e96cc2930f5209771281ec0bf5907b1d1f))

## [10.0.5](https://github.com/webtorrent/torrent-discovery/compare/v10.0.4...v10.0.5) (2023-02-01)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.4 ([#98](https://github.com/webtorrent/torrent-discovery/issues/98)) ([9d60766](https://github.com/webtorrent/torrent-discovery/commit/9d60766786f8fc66e7416dc3634d5eaf1ab80526))

## [10.0.4](https://github.com/webtorrent/torrent-discovery/compare/v10.0.3...v10.0.4) (2023-01-26)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.3 ([#96](https://github.com/webtorrent/torrent-discovery/issues/96)) ([3db7e0e](https://github.com/webtorrent/torrent-discovery/commit/3db7e0e3f69d2c35ff7d838b904c02f7e26bde11))

## [10.0.3](https://github.com/webtorrent/torrent-discovery/compare/v10.0.2...v10.0.3) (2023-01-25)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^11.0.2 ([d21f541](https://github.com/webtorrent/torrent-discovery/commit/d21f54144e8a2f337764bca18f045d6a8d9d5671))

## [10.0.2](https://github.com/webtorrent/torrent-discovery/compare/v10.0.1...v10.0.2) (2023-01-25)

### Bug Fixes

- imports ([#94](https://github.com/webtorrent/torrent-discovery/issues/94)) ([9187ba2](https://github.com/webtorrent/torrent-discovery/commit/9187ba2de2d22809432db1de4875ae4987479df3))

## [10.0.1](https://github.com/webtorrent/torrent-discovery/compare/v10.0.0...v10.0.1) (2023-01-24)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to v11 ([#89](https://github.com/webtorrent/torrent-discovery/issues/89)) ([3eeb978](https://github.com/webtorrent/torrent-discovery/commit/3eeb978db585d931115a932f1d78b9f639a2f551))
- **deps:** update dependency bittorrent-lsd to v2 ([#90](https://github.com/webtorrent/torrent-discovery/issues/90)) ([e2e44a5](https://github.com/webtorrent/torrent-discovery/commit/e2e44a5813fd6e25b8498cd46b16d7fb8e3a82db))
- **deps:** update dependency bittorrent-tracker to v10 ([#91](https://github.com/webtorrent/torrent-discovery/issues/91)) ([eb664bb](https://github.com/webtorrent/torrent-discovery/commit/eb664bb42c82afd8a71f1b6c379f0f58e4de9ea3))

# [10.0.0](https://github.com/webtorrent/torrent-discovery/compare/v9.4.15...v10.0.0) (2022-12-06)

### Features

- esm ([#87](https://github.com/webtorrent/torrent-discovery/issues/87)) ([83873a9](https://github.com/webtorrent/torrent-discovery/commit/83873a9e707691a0afb8af34b3b07824b6e84f01))

### BREAKING CHANGES

- ESM only

- feat: esm

- Update index.js

Co-authored-by: Diego Rodríguez Baquero <github@diegorbaquero.com>

Co-authored-by: Diego Rodríguez Baquero <github@diegorbaquero.com>

## [9.4.15](https://github.com/webtorrent/torrent-discovery/compare/v9.4.14...v9.4.15) (2022-12-05)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^10.0.7 ([1c77c08](https://github.com/webtorrent/torrent-discovery/commit/1c77c08d3ac6878f1a73b7b578b7c5a0f8247d42))

## [9.4.14](https://github.com/webtorrent/torrent-discovery/compare/v9.4.13...v9.4.14) (2022-10-08)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^10.0.6 ([#85](https://github.com/webtorrent/torrent-discovery/issues/85)) ([f877599](https://github.com/webtorrent/torrent-discovery/commit/f877599aab13f67a00b152f907f01896a661c527))

## [9.4.13](https://github.com/webtorrent/torrent-discovery/compare/v9.4.12...v9.4.13) (2022-06-22)

### Bug Fixes

- **deps:** update webtorrent ([#79](https://github.com/webtorrent/torrent-discovery/issues/79)) ([79aabec](https://github.com/webtorrent/torrent-discovery/commit/79aabec64b6b94a2583fd24163d853f99ea6124a))

## [9.4.12](https://github.com/webtorrent/torrent-discovery/compare/v9.4.11...v9.4.12) (2022-05-11)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^9.18.6 ([#78](https://github.com/webtorrent/torrent-discovery/issues/78)) ([29a6e37](https://github.com/webtorrent/torrent-discovery/commit/29a6e3715751678d85341e09622edcbace02dab2))

## [9.4.11](https://github.com/webtorrent/torrent-discovery/compare/v9.4.10...v9.4.11) (2022-05-11)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.4 ([#74](https://github.com/webtorrent/torrent-discovery/issues/74)) ([24e1583](https://github.com/webtorrent/torrent-discovery/commit/24e158352672aa8d1645f34ef43742001313be59))

## [9.4.10](https://github.com/webtorrent/torrent-discovery/compare/v9.4.9...v9.4.10) (2022-03-25)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^9.18.5 ([409ddba](https://github.com/webtorrent/torrent-discovery/commit/409ddba4f2df5fd02889638fa3ffed2442a5e678))

## [9.4.9](https://github.com/webtorrent/torrent-discovery/compare/v9.4.8...v9.4.9) (2022-03-06)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^9.18.4 ([8ace382](https://github.com/webtorrent/torrent-discovery/commit/8ace3824682170f4e393b49bb635969965162c0d))

## [9.4.8](https://github.com/webtorrent/torrent-discovery/compare/v9.4.7...v9.4.8) (2022-03-03)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.3 ([#66](https://github.com/webtorrent/torrent-discovery/issues/66)) ([0e0b95d](https://github.com/webtorrent/torrent-discovery/commit/0e0b95d66abd19cd36c544e7092bb327848db172))

## [9.4.7](https://github.com/webtorrent/torrent-discovery/compare/v9.4.6...v9.4.7) (2021-10-29)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^9.18.3 ([2735142](https://github.com/webtorrent/torrent-discovery/commit/27351424b259ae4e691428aa86b0ebbe96fba31e))

## [9.4.6](https://github.com/webtorrent/torrent-discovery/compare/v9.4.5...v9.4.6) (2021-09-02)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^9.18.2 ([34c215b](https://github.com/webtorrent/torrent-discovery/commit/34c215b831fb657b47ae0aafdf7c912603db81bb))

## [9.4.5](https://github.com/webtorrent/torrent-discovery/compare/v9.4.4...v9.4.5) (2021-09-01)

### Bug Fixes

- **deps:** update dependency bittorrent-tracker to ^9.18.1 ([81853fd](https://github.com/webtorrent/torrent-discovery/commit/81853fdfd334099c60cfbd6672a3c3bcd415d0c9))

## [9.4.4](https://github.com/webtorrent/torrent-discovery/compare/v9.4.3...v9.4.4) (2021-08-05)

### Bug Fixes

- **deps:** update dependency bittorrent-dht to ^10.0.2 ([edd9f14](https://github.com/webtorrent/torrent-discovery/commit/edd9f14c41782225f1e8f40cd5d66755ae33ba18))

## [9.4.3](https://github.com/webtorrent/torrent-discovery/compare/v9.4.2...v9.4.3) (2021-08-04)

### Bug Fixes

- **deps:** update dependency debug to ^4.3.2 ([#52](https://github.com/webtorrent/torrent-discovery/issues/52)) ([948a2bb](https://github.com/webtorrent/torrent-discovery/commit/948a2bb717b5ba2b0194afd8c1b3feee5751d0ef))
- **deps:** update dependency run-parallel to ^1.2.0 ([#54](https://github.com/webtorrent/torrent-discovery/issues/54)) ([9174b64](https://github.com/webtorrent/torrent-discovery/commit/9174b64e7e53daab0f202ad771520effeca4f7e0))
- **deps:** update webtorrent ([#53](https://github.com/webtorrent/torrent-discovery/issues/53)) ([349392b](https://github.com/webtorrent/torrent-discovery/commit/349392bcc6baebde8736d9a5750e77b17b325c5c))

## [9.4.2](https://github.com/webtorrent/torrent-discovery/compare/v9.4.1...v9.4.2) (2021-07-23)

### Bug Fixes

- ignore github folder ([f6ae2bd](https://github.com/webtorrent/torrent-discovery/commit/f6ae2bd229ee4848857ec31b051e46c7292ed6a7))

## [9.4.1](https://github.com/webtorrent/torrent-discovery/compare/v9.4.0...v9.4.1) (2021-07-23)

### Bug Fixes

- add semantic release, switch CI ([691b09d](https://github.com/webtorrent/torrent-discovery/commit/691b09d6aaae92cba921ca743b8b9b92011a4edb))
