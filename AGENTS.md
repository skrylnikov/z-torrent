# AGENTS.md

Guidelines for AI coding agents working in this repository.

## Project Overview

Z-Torrent is a streaming torrent client for Node.js and the browser. This is a TypeScript monorepo using Turborepo, Node.js 24+ (26 for development) and pnpm, containing multiple packages for BitTorrent protocol implementation.

## Build/Lint/Test Commands

### Root-level commands (run from project root)

```bash
# Install dependencies
pnpm install

# Build all packages
pnpm run build

# Run all tests across all packages
pnpm run test

# Run live tests (network-dependent tests)
pnpm run test-live

# Lint all packages
pnpm run lint

# Fix lint issues automatically
pnpm run lint:fix

# Lint with type information after building workspace dependencies
pnpm run lint:types

# Format code with Oxfmt
pnpm run format

# Check formatting without modifying files
pnpm run format:check

# Clean all build artifacts
pnpm run clean
```

### Package-level commands (run from within a package directory)

```bash
# Build a specific package
cd packages/<package-name>
pnpm run build

# Run tests for a specific package
pnpm run test

# Run a single test file
pnpm exec vitest run test/path/to/test.test.ts

# Example: Run a single test in the Node.js package
cd packages/node
pnpm exec vitest run test/node/client-deselect.test.ts

# Run size limit check
pnpm run size
```

### Running specific test patterns

```bash
# Run tests matching a pattern
pnpm exec vitest run --testNamePattern="test name here"

# Run tests in a specific directory
pnpm exec vitest run test/node/
```

## Code Style Guidelines

### Formatting (Oxfmt)

- **No semicolons** (`semi: false`)
- **Single quotes** for strings (`singleQuote: true`)
- **Trailing commas** ES5 style (`trailingComma: 'es5'`)
- **Print width** 100 characters (`printWidth: 100`)

### TypeScript Configuration

- **Target**: ES2022
- **Module**: NodeNext with NodeNext resolution
- **Strict mode**: enabled
- **ESM**: This project uses ES modules (`"type": "module"`)

### Import Organization

Order imports as follows, with blank lines between groups:

1. Node.js built-in modules
2. External packages (npm dependencies)
3. Internal workspace packages (`workspace:*`)
4. Relative imports (always include `.js` extension)

```typescript
// 1. Node.js built-ins
import path from 'path'
import { createServer } from 'http'

// 2. External packages
import bencode from 'bencode'
import { Duplex } from 'streamx'

// 3. Workspace packages
import { ZTorrentCore } from 'z-torrent-core'

// 4. Relative imports (note .js extension for ESM)
import { createNodePlatformAdapter } from './platform.js'
import ConnPool from './lib/conn-pool.js'
```

### Naming Conventions

- **Variables and functions**: camelCase
  - `const torrentPieces = []`
  - `function parseTorrent() {}`
- **Classes, types, interfaces**: PascalCase
  - `class Wire extends Duplex {}`
  - `interface ExtendedHandshake {}`
  - `type RequestCallback = (err: Error | null, buffer: Uint8Array | null) => void`
- **Constants**: SCREAMING_SNAKE_CASE
  - `const BITFIELD_GROW = 400000`
  - `const KEEP_ALIVE_TIMEOUT = 55000`
- **Private class members**: Prefix with underscore
  - `this._buffer = []`
  - `this._onHandshake()`
- **File names**: kebab-case for utilities, PascalCase for classes
  - `conn-pool.ts`, `torrent-discovery.ts`

### Error Handling

- Throw `Error` objects with descriptive messages:
  ```typescript
  throw new Error('infoHash and peerId MUST have length 20')
  ```
- Use callbacks with error-first pattern for async operations:
  ```typescript
  function doSomething(cb: (err: Error | null, result?: Data) => void) {
    // ...
  }
  ```
- Use Promises/async-await for modern async code:
  ```typescript
  async function fetchData(): Promise<Data> {
    const result = await someAsyncOp()
    return result
  }
  ```
- Handle errors gracefully and emit appropriate events:
  ```typescript
  if (err) {
    this._debug('Error: %s', err.message)
    this.destroy()
    return
  }
  ```

### Class Structure

- Use class properties with type annotations
- Initialize properties in constructor or use definite assignment
- Use arrow functions for methods used as callbacks to preserve `this`:
  ```typescript
  _onMessage = (buffer: Uint8Array): void => {
    // 'this' is correctly bound
  }
  ```

### Debugging

Use the `debug` package with namespaces **`@z-torrent/<package>:<scope>`** (match the workspace package name after `@z-torrent/`, plus a logical scope for the file or subsystem).

```typescript
import Debug from 'debug'
const debug = Debug('@z-torrent/core:protocol:wire')

// In methods
this._debug('got handshake i=%s p=%s', infoHash, peerId)
```

In Node.js, enable with e.g. `DEBUG=@z-torrent/core:*` or `DEBUG=@z-torrent/*`. In the browser, use `localStorage.setItem('debug', '@z-torrent/*')`.

### Type Annotations

- Always annotate function parameters and return types
- Use `Uint8Array` instead of `Buffer` where possible for cross-platform compatibility
- Use type imports for types-only imports:
  ```typescript
  import type { Extension } from './types.js'
  ```

### Comments

- Do not add per-file MIT/license banners; full license text lives in each package’s `LICENSE` (and root `LICENSE` where applicable).
- Use JSDoc for public APIs
- Avoid inline comments that explain what code does; prefer self-documenting code

## Rust and application layout

- The root Cargo workspace builds apps/desktop, apps/server, crates/app-core and crates/extension-manager. Run cargo test --workspace --locked and cargo fmt --all --check at the root.
- crates/engine and extensions retain separate Cargo lockfiles. Run their tests with --manifest-path. Use make -C native for the native builds. Language adapters live in bindings/, integration tests in tests/native/, benchmark runners and results in benchmarks/native/, and Blood in experiments/blood/.
- apps/site is built with pnpm run build:site. apps/web-portal, apps/seed-server and apps/server/web share the root pnpm workspace and lockfile.
- The extension catalog lives in extensions/catalog.json. Run python3 extensions/catalog.py to check it.

## Monorepo Structure

```
packages/
├── core/                 # Shared engine, protocol, metainfo, tracker base and extensions
├── node/                 # TCP/uTP, discovery, DHT, tracker server, creation and CLIs
└── browser/              # WebRTC, WebSocket tracker client and service worker
tools/
├── publish/              # Site publishing CLI
└── host-sdk/             # Portal SDK
tests/fixtures/           # Private fixtures and metadata integration tests
```

## Testing

- Tests use Vitest on Node.js
- Import test utilities: `import { test, expect } from 'vitest'`
- Test files use `.test.ts` suffix
- Use `describe` and `test` for organization:

  ```typescript
  import { test, expect } from 'vitest'

  test('description of test', () => {
    expect(something).toBe(expected)
  })
  ```

- For async tests, return a Promise or use async/await:
  ```typescript
  test('async operation', async () => {
    const result = await someAsyncOp()
    expect(result).toBeDefined()
  })
  ```
- Use `@z-torrent/fixtures` package for test data

## Before Committing

1. Run `pnpm run format` and review any automated changes.
2. Run `pnpm run check` for formatting, build, TypeScript and type-aware Oxlint checks.
3. Run `pnpm run test`.

## Important Notes

- Always use `.js` extension in import paths for ESM compatibility
- The project uses `uint8-util` for Uint8Array utilities instead of Node's Buffer
- Use `tsdown` for building (configured via package.json scripts)
- Workspace dependencies use `workspace:*` protocol
- Check existing code in similar packages for patterns before implementing new features
