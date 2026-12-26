# Optional extensions (developer preview)

See the [Rust SDK and panel tutorial](sdk/README.md) to build your own package.

Open **Settings → Extensions** in Desktop or Server. Install Transmission to
install its optional Wasmi runtime automatically. You can also install the
runtime separately or import a trusted local `.zext` package. Neither application
links Wasmi. Managed read-only panels use stdin/stdout with no listening port or
password. The first request starts a Wasmi process. Subsequent requests reuse
it until another package is selected, the extension is disabled or the app
closes. Each manager retains at most one panel process. Switching packages
loads a new process. HTTP integrations such as Transmission keep a dedicated
process and a configurable loopback port per enabled integration.

Use a current host with support for `--panel`. A bundled host can serve panels
alongside an older installed RPC runtime. Without a bundled host, the manager
recognizes the legacy RPC password error on panel startup and downloads a
checksum-verified panel host from the pinned release. It saves the new host
selection after a valid response and leaves the RPC host in place.

Desktop streams media through a
shared OS-assigned loopback port. AVI and MKV playback may also open a temporary
loopback stream for transcoding.

1. While disabled, choose a free port and grant download management for Sonarr
   or Radarr. Grant file deletion separately only if needed.
2. Enable the package, copy its password and use the Transmission download
   client with username `ztorrent` and URL base `/transmission/`.
3. Disable before changing permissions or removing a package. Remove all
   packages before uninstalling the runtime.

Changes apply immediately and enabled packages restart with the app.
Protect the app data directory. Its `extensions/manager.json` contains plaintext
RPC passwords (mode 0600 on Unix). Server exposes status via GET
`/api/extensions`, actions via JSON POST to that path and import via binary
POST to `/api/extensions/package`. Use the server bearer token for all three.
See [manager_smoke.py](manager_smoke.py) for requests.

The supplied Transmission adapter supports a subset of
`session-get`, `session-stats` and `torrent-get`. Write access is off by default.
Tested with the built-in Transmission clients in Sonarr 4.0.20.3014 and Radarr
7.1.2.11103 on OrbStack. See the Docker test below for coverage.

## Torrent Dashboard, Auto Cleaner and Watch Folder

Open Settings → Extensions to install and enable each package. Use the gear
beside Auto Cleaner or Watch Folder to configure it. Refresh a sidebar
section for a new snapshot.

- Torrent Dashboard shows transfer rates, totals, completion, job states
  and the six busiest transfers.
- Auto Cleaner starts in preview mode. Only fully verified torrents without
  errors qualify. The initial ratio threshold is 2.00. The second threshold
  defaults to 168 hours of active seeding and starts unchecked. A zero download
  count never satisfies the ratio rule. Choose all or any for two active rules.
  Automatic removal and permanent payload deletion are separate opt-ins.
  Disabling the extension switches it back to preview. Active rules otherwise
  persist across restarts. Automatic deletion bypasses the trash.
- Watch Folder starts disconnected. Choose a trusted local folder on Desktop
  or connect the server inbox at `ZT_DATA/watch`. Mount that directory when
  using Docker. Existing and new regular .torrent files start downloads.
  No recursion or symlink imports. Successful imports leave the input in
  place and store a SHA-256 marker in the extension data directory to prevent
  reimport after restart or cleanup.

The manager runs one background loop with a five-second delay and processes
at most one item per configured extension per pass. The manifest declares a
native automation type. Only settings explicitly saved by the user authorize
actions. The Wasm module formats the preview and cannot submit file paths or
removal requests. Run `python3 -B extensions/automation_smoke.py` after building
the extensions and debug server to test both cleanup modes in a temporary profile.

## Disk Analyzer and Ratio Monitor

Install and enable either read-only extension in Settings → Extensions. Open
its sidebar section and use Refresh for an updated snapshot.

- Disk Analyzer groups verified bytes by file type and ranks the eight largest
  torrents by verified bytes. Bars show shares of the verified total. Remaining
  bytes include skipped files. Counts are per torrent and may differ from
  physical usage due to shared files, preallocation or filesystem compression.
- Ratio Monitor divides total sent bytes by total received bytes across the
  current torrents. The top eleven entries show progress toward a 1.00 ratio.
  Torrents with zero received bytes contribute uploads to the total and are
  counted separately from the ranking. A zero denominator displays a dash.

## Media Player

Build with `./extensions/build.sh`, install and enable Media Player in Settings → Extensions.
Movies and Music appear in the sidebar only while the extension is running.
Select a card to start playback. Scrolling loads more items automatically.
Search filters the loaded items and scanning continues while the list is short.
Artwork loads asynchronously and verified thumbnails are reused across tracks.

Artwork is read from verified files in the torrent. The client looks for matching
basenames, name-poster, poster, cover, folder and front in the media directory
or torrent root. JPEG, PNG, WebP and embedded MP3 ID3 artwork are supported.
Images and tags are limited to 4 MiB. No external metadata service is queried.
Refresh to pick up newly added downloads. The extension requires read access
only. Each batch is ordered alphabetically. Playback advances through loaded music on Web and macOS.

- Web keeps a floating player open when you leave settings. It supports
  seeking, skipping, collapsing and closing.
- macOS and Web keep music controls at the bottom of the main window.
  macOS embeds AVKit in the main window. Back stops playback and returns to the library.
  AVI and MKV require ffmpeg and ffprobe under /opt/homebrew/bin or /usr/local/bin.
  A private loopback HLS stream converts requested two-second segments to H.264
  and stereo AAC in memory. A seek more than a minute away cancels conversion
  of distant segments. The title bar shows the requested segment and elapsed
  wait time during a seek, including when AVKit pauses playback. Retry rebuilds
  the stream at the pending segment or the last reported playback position. Closing the player shuts down the stream.
- Windows and Linux open the selected stream in the default browser.
- Decoding depends on installed system or browser codecs. The catalog recognizes AVI, MP4, M4V, MOV, WebM, MKV, MP3, M4A,
  FLAC, OGG, Opus, WAV and AAC.

The media route supports GET, HEAD and a single byte range. A GET reads
verified data in chunks of up to 128 KiB with a 60 s timeout per chunk.
Resume paused downloads and select the file before playing.

The host uses a file-scoped Rust playback reader for each response. It
prioritizes missing bytes at the current position, then a 10 s near window
with piece deadlines and a further window ending 60 s ahead. These are
scheduling targets bounded by the file end. Playback can begin before
either window fills. A sustained bandwidth shortfall allows up to 2 s
of additional refill time during sequential reads. A seek moves the
window. Closing an older range cannot clear a newer reader's window.
Concurrent reads retain their immediate priorities. The most recent
playback read per torrent controls prefetch. Cover reads leave it intact.

The first estimate is 1 MB/s for video, 192 kB/s for WAV, 100 kB/s for
FLAC and 32 kB/s for other audio. When the player reports duration, the
host uses file size divided by seconds (up to 64 MB/s) for subsequent
chunks. Variable-rate content and direct links without player feedback
can have less precise windows. The Web UI posts duration and file token
to the authenticated /api/media/duration endpoint. macOS reports it from
AVKit. Windows and Linux open a loopback page in the browser, with the
token in the URL fragment. The Wasm guest needs no additional permissions.

Desktop binds a loopback listener on demand. On Server, forward `/media/`
as well as `/api/` through the same HTTPS origin. Redact playback URLs
from logs. Anyone with a valid URL can read its one file. New requests
expire six hours after a file URL is first issued. Refresh to renew expired URLs.
Disabling the extension also cancels active streams.

After building Server and the packages, test using Python 3 and FFmpeg.

```sh
python3 -B extensions/media_smoke.py
# With a built Web UI and Playwright Chromium, measure click to first frame,
# seek to 16 s and waiting events outside startup and seek on a local web seed.
python3 -B extensions/media_smoke.py --chromium
# macOS only, tests embedded MP4, MKV and AVI and MKV playback, seeking, teardown and music
(cd apps/desktop && cargo build --locked --example media_smoke)
python3 -B extensions/media_smoke.py --avkit
```

## Build and run

From the checkout root on macOS or Linux, with Rust, Python 3 and OpenSSL:

```sh
rustup target add wasm32-unknown-unknown
./extensions/build.sh
```

Debug builds discover the files in `extensions/target/release` directly.
For offline release builds, extract `extensions/target/extension-assets-<os>-<arch>.zip`
beside the executable so it has an adjacent `extension-assets` directory.
Only use files from a trusted source. The installer will run native code from
this directory, so restrict write access to it.

If local assets are absent, installation requires a GitHub release tagged
`extensions-v0.1.1`. Run the manual **Extension assets** workflow and upload
the unpacked contents of its `extensions-release` artifact to that release.
The workflow builds files only. SHA256SUMS comes from the same release and
checks integrity without providing independent signatures.

## Legacy environment configuration

Setting `ZT_EXTENSION_HOST` selects external management for one package.
Unset it and restart to return to the settings manager.

```sh
export ZT_EXTENSION_HOST="$PWD/extensions/target/release/ztorrent-extension-host"
export ZT_EXTENSION_PACKAGE="$PWD/extensions/target/release/transmission.zext"
export ZT_EXTENSION_PASSWORD="$(openssl rand -hex 24)"
export ZT_EXTENSION_BIND=127.0.0.1:9091
(cd apps/desktop && cargo run --locked)
```

For Server use the same environment and run the [server](../apps/server/README.md)
with its own distinct `ZT_PASSWORD`. Use a separate extension port per instance.
The standard Docker image contains neither the host nor the package.


Only use a trusted absolute executable path and trusted packages. The native
child runs as the application user. Packages are unsigned. The host accepts loopback connections only. Authenticate as
`ztorrent` with the extension password. First GET `/transmission/rpc`, then send
the HTTP 409 response's `X-Transmission-Session-Id` header with JSON POSTs.
For example, send `{"method":"torrent-get","arguments":{"fields":["id","name"]}}`.

## Queue management

Set `ZT_EXTENSION_WRITE=1` before starting Desktop or Server to give the selected
package write access to **all** torrents. Categories are labels, not access controls.
Leave this variable unset for read-only access. The host also checks the package
manifest. A package with only `torrents.read` cannot submit commands.

| RPC method | Supported arguments |
| --- | --- |
| torrent-add | Base64 `metainfo` or magnet `filename`, optional `paused`, `labels` and the configured `download-dir` or one direct category subfolder |
| torrent-start, torrent-stop | Explicit `ids` by hash or session ID |
| torrent-set | Explicit `ids` and any combination of `labels`, `seedRatioMode`, `seedRatioLimit`, `seedIdleMode`, `seedIdleLimit` |
| queue-move-top, queue-move-up, queue-move-down, queue-move-bottom | Explicit `ids`, preserving order within the selection |
| torrent-remove | Explicit `ids`, optional `delete-local-data` (off by default) |

For example, send `{"method":"torrent-set","arguments":{"ids":[0],"labels":["sonarr"]}}`
using an actual ID from torrent-get. IDs can change after restart. Labels are
saved with the native session. Duplicate adds keep the original labels and state.

A magnet immediately returns its reserved ID and hash. Metadata lookup runs
in the background for up to 120 seconds, with a maximum of 64 pending entries.
RPC exposes these entries with `metadataPercentComplete: 0`. Changes to labels,
limits, order and pause state carry over when metadata arrives. Removing the
entry cancels lookup. Remove and re-add a failed magnet to retry. Pending entries
live in the bridge until registration and do not survive a host or app restart.
HTTP requests use Axum's default 2 MiB body limit including Base64 overhead.

### Queue and seeding policies

Set `ZT_DOWNLOAD_SLOTS=3` to allow three simultaneous payload downloads.
The default of zero is unlimited. Waiting downloads have Transmission status 3
and are automatically promoted when slots free up. Paused jobs and seeds do
not consume slots. Reordering changes which downloads run when slots are full.
The native engine persists ranks and rules after registration.

For a ratio of 1.5 or 30 minutes without uploads, send
`{"method":"torrent-set","arguments":{"ids":[0],"seedRatioMode":1,"seedRatioLimit":1.5,"seedIdleMode":1,"seedIdleLimit":30}}`.
Mode 1 enables a limit. Modes 0 and 2 clear it (no global defaults).
The first reached threshold pauses the seed. Idle means time without new
uploads while actively seeding. A ratio of zero stops after completion.
Clear reached limits before resuming to avoid another automatic pause.

### File deletion

Only enable `ZT_EXTENSION_DELETE=1` for trusted packages. It additionally requires
`ZT_EXTENSION_WRITE=1`, the `files.delete` permission and an explicit
`delete-local-data: true` in the RPC call. This applies to every registered
disk torrent, including locally created seeds. The engine checks file identities
against open handles before removal. It unlinks individual payload paths and
leaves directories, unrelated files and other hard links in place. Deletion is
not transactional. An I/O error can leave files behind after unregistering.

## Preview ABI 1

A .zext is a stored ZIP containing [manifest.json](transmission/manifest.json)
and extension.wasm. The route is a literal path. Transport `json` uses Basic auth,
and `transmission` adds the session challenge. Declare `["torrents.read"]` or `["torrents.read","torrents.write"]`. Append `"files.delete"` for optional removal of payloads.
This grants the whole torrent snapshot including local directories and errors.

The host writes byte 1 to stdout for a snapshot. The application returns a
big-endian u32 length followed by a UTF-8 JSON object on stdin. The host passes
`request`, `torrents`, `directory` and effective `writable` to a fresh WebAssembly
Core instance. The guest can return a final JSON reply or a single
`{"$command":{"op":"pause","ids":[0]}}` request. The host sends permitted actions
as opcode 2 followed by length-prefixed JSON. The app validates the action and
returns a framed result. The host calls the guest once more with the original
input plus `response` to format the final RPC reply. See [Action](../crates/extension-manager/src/bridge/queue.rs)
for the command schema. There are no imports or WASI. The guest exports:

- `memory` for input and output.
- `zt_alloc(i32 length) -> i32` returning the writable input offset.
- `zt_request_v1(i32 offset, i32 length) -> i64` returning the output offset in
  the upper 32 bits and the byte length in the lower 32 bits. Output is UTF-8 JSON.

The current Wasmi backend limits each call to 64 MiB linear memory and 100 million
fuel units. Module, snapshot and reply each have an 8 MiB limit. A host failure
leaves the application running. Restart the application to recover the extension.

## Integration tests

After building the package, from the checkout root:

```sh
(cd extensions && cargo test --locked)
(cd apps/server && cargo build --locked)
python3 extensions/smoke.py
python3 extensions/manager_smoke.py
# Without ZT_EXTENSION_HOST
(cd apps/desktop && cargo test --locked managed_extension -- --ignored)
# With the extension variables above and a free loopback port
(cd apps/desktop && ZT_EXTENSION_WRITE=1 cargo test --locked extension_queue -- --ignored)
```

The Desktop test resolves a magnet and checks downloaded bytes using a local tracker and seed.
The smoke test uses temporary server state, a fixture torrent and disabled public
discovery. On POSIX it uses pgrep to identify and stop its test server's only
child, then verifies that the server can still resume the torrent.

## Docker import test

Run the build steps above, including the debug server build. On macOS with
OrbStack, FFmpeg (libx264 and AAC), Docker and Python 3, run from the repo root:

```sh
TMPDIR=/private/tmp python3 -B extensions/arr_smoke.py
```

This launches the local Z-Torrent Server and host with temporary state, then
starts fresh LinuxServer Sonarr and Radarr containers on random loopback ports.
The containers need access to host loopback via `host.docker.internal` and
the temporary directory via bind mounts. Docker pulls the latest images and
the apps use their public metadata services. FFmpeg generates synthetic video
with a silent track. Real catalog titles and an advertised release size are
used only for matching and quality rules. No external media or indexer is needed.

Both apps test and save their built-in Transmission client, then receive a
release via `release/push`. The test checks the imported files and the retained
payloads byte for byte, then verifies post-import labels and seeding status.
It uses RPC to set separate ratio and one-minute idle limits, waits for both
seeds to stop, removes the original downloads and rechecks the library copies.
Containers and temporary state are removed on exit. Docker keeps cached images.

To reproduce the connection manually, use host `host.docker.internal`, port
9091 (or the configured extension port), URL base `/transmission/`, username
`ztorrent` and the extension password. Enable writes and mount the download
directory at the same absolute path in both containers. Give each app a
separate category. Sonarr may append its category to the download directory.
The extension accepts a single non-hidden child directory and preserves that
location across label changes and restarts. Enable automatic removal only if
you want the client to remove the source after import and seeding.

## Official catalog

Register a guest in Cargo.toml and [catalog.json](catalog.json). Match the manifest ID
and use the Cargo package name for the directory. Run `python3 extensions/catalog.py`
from the repository root to validate IDs, then run `sh extensions/build.sh`.
The queue panel is a separate SDK example. Rebuild both applications to embed changes.

Desktop and Server share [the manager](../crates/extension-manager/src/manager.rs).
GET /api/extensions returns the catalog. POST to the same endpoint with
`{"action":"install","id":"dev.ztorrent.transmission"}` to install a listed package.
Existing install commands remain supported. Local imports use the package endpoint.
