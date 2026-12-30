# Native distribution

Verify registry ownership and versions before each release. The native matrix produces archives for separate publication.

## Node.js

The JS package declares `@z-torrent/native` as an optional peer. Applications using Rust install both packages. The [loader](../bindings/node/loader/package.json) resolves an exact-version platform package from its own [optional dependencies](https://docs.npmjs.com/cli/v11/configuring-npm/package-json/#optionaldependencies). Explicit paths take precedence. There is no postinstall download.

```js
import { createClient } from '@z-torrent/node/native'

const client = createClient()
```

The main entry supports `createClient({ engine: 'rust' })`. The loader also exports `addonPath`. The [Node-API](https://nodejs.org/api/n-api.html#implications-of-abi-stability) v8 addon exports Z-Torrent ABI version 1. The TypeScript adapter accepts earlier unversioned builds with subscription support.

### Build and test

The [native workflow](../.github/workflows/native-packages.yml) builds from source for Darwin arm64 and x64, Linux glibc x64 and arm64 and Linux musl x64. Each job tests its own tarballs on Node 24 and 26 and uploads them with SHA-256 checksums. The workflow has read-only repository permissions. Native packages live outside the Changesets workspace. Keep platform and loader versions identical. Release only one copy of the loader after all platform archives have passed.

For local builds, first build `@z-torrent/node`, then follow the [native prerequisites](README.md#build). On macOS the packer uses ad hoc signatures on staged copies. Linux requires patchelf. The platform package contains the Node addon, Rust session library, C header and documentation. From the repository root run

```sh
make -C native node
node --test bindings/node/platform.test.cjs
python3 bindings/node/pack.py
python3 bindings/node/smoke.py
python3 bindings/node/smoke.py --manager pnpm
```

The packer writes a loader and a single platform tarball to `native/dist/npm`. A temporary loopback registry serves those archives. The smoke test bundles the built native entry with its JS dependencies and checks platform installation, a byte-for-byte TCP transfer and the error when optional packages are omitted.

### Publish from GitHub Actions

The loader and all five platform packages trust `skrylnikov/z-torrent` and [native-publish.yml](../.github/workflows/native-publish.yml) through npm OIDC. The JS packages, including `@z-torrent/manifest`, use [release.yml](../.github/workflows/release.yml). Keep the workflow filenames aligned with the npm settings. Neither workflow needs a long-lived npm publish token.

Select a successful Native npm packages run for the current `main` commit. If the branch has advanced, build again from the new commit. Supply the numeric run ID to the publish workflow.

```sh
gh run list --workflow native-packages.yml --branch main
gh workflow run native-publish.yml --ref main -f build=RUN_ID
```

The workflow checks the source commit and archive checksums, then submits the platform packages followed by the loader. npm may take several minutes to serve the new versions. Verify all six registry SHA-512 digests against the build artifacts and run the [transfer example](../packages/node/docs/get-started.md) from a clean installation.

For distribution, pin toolchains and dependencies, inventory third-party licenses and notices, and review signing and redistribution requirements. Test the deployment floor of **all** bundled libraries, including the Rust session library. Run tests on a clean runner without build paths. For Linux, test glibc and musl separately, declare `libc`, check shared library versions and use origin-relative paths. Windows needs a socket port first.

## Rust and C

The [Rust crate](../crates/engine/README.md) ships the safe Tokio API and the managed C ABI in a single package. The default build produces an rlib and cdylib without libdatachannel. Managed WebRTC uses the Rust `webrtc` feature. The old single-peer exports have been removed. Announce this breaking C ABI change in the next release and ship the matching header. Document the removal of the `rqbit` feature and the [state migration procedure](SESSION.md) in the release notes.

Publish the matching workspace `z-torrent-utp` and `z-torrent-dht` versions before packaging `ztorrent-rust` for crates.io. Cargo uses registry versions for path dependencies in published packages.

Check the default package from the repository root with Python 3.11+ and Cargo. The script runs `cargo package`, copies the verified sources outside the checkout and executes the public API tests as a separate consumer. It reuses the Cargo build cache.

```sh
python3 tests/native/rust-package.py
```

The manifest targets crates.io. Before publishing, run [cargo publish --dry-run](https://doc.rust-lang.org/cargo/reference/publishing.html) from a clean checkout. Test optional features on each supported platform with the appropriate native dependencies.

For non-Rust hosts, attach platform archives with the matching C header, runtime libraries, notices and checksums to a GitHub Release. Run a C consumer outside the checkout for each archive.

## Release order

1. Track all required native sources in Git. Build artifacts from the same commit in a runner matrix without publishing credentials. Test the actual archives and retain their digests.
2. Keep the current Changesets group for JS. Use a separate native version and workflow. Publish platform packages first, verify availability and publish the loader last. Retry partial releases only after checking the integrity of existing versions. Use [public scoped access](https://docs.npmjs.com/creating-and-publishing-scoped-public-packages/) and configure [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/) for each package and exact workflow. Limit OIDC permissions to publishing jobs.
3. For Rust, publish any sys dependency before its consumer. Bootstrap the initial crate with a scoped API token, then configure [crates.io trusted publishing](https://crates.io/docs/trusted-publishing) for subsequent releases. Keep the Cargo and npm credentials separate.
