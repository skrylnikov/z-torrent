# Rust extension SDK · ABI 1

Use the [queue panel](../queue-panel/src/lib.rs) as a read-only example or
[Transmission](../transmission/src/lib.rs) for an RPC adapter. Both use the same
host and guest exports. The SDK is a local path dependency.

From the repository root, build both examples with `./extensions/build.sh`
after installing the `wasm32-unknown-unknown` target. In Desktop or Server
open Settings → Extensions, import `extensions/target/release/queue-panel.zext`,
enable it and select **Open panel**. **Refresh panel** requests a new snapshot.

## Create a standalone extension

Create a Rust library outside this workspace. Set the library crate type to
`cdylib` and adjust the path to your checkout.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
ztorrent-extension-sdk = { path = "/path/to/z-torrent/extensions/sdk" }
```

Save this as `src/lib.rs`.

```rust
use ztorrent_extension_sdk::serde_json::{Value, json};

ztorrent_extension_sdk::extension!(respond);

fn respond(input: &Value) -> Value {
    let count = input["torrents"].as_array().map_or(0, Vec::len);
    json!({"title":"Queue", "rows":[{"label":"Torrents","value":count.to_string()}]})
}
```

Save this as `manifest.json` with a unique ID.

```json
{
  "id": "example.count",
  "abi": 1,
  "transport": "json",
  "route": "/count",
  "permissions": ["torrents.read"],
  "panel": true
}
```

For a crate named `count`, run the following in the crate root.

```sh
cargo build --release --target wasm32-unknown-unknown
python3 /path/to/z-torrent/extensions/sdk/pack.py manifest.json \
  target/wasm32-unknown-unknown/release/count.wasm count.zext
```

The manager validates the package with the installed host at import time.
For managed read-only panels, `route` remains ABI 1 metadata. The manager
sends the snapshot and `request` together over stdin and reads the result
from stdout. Each frame has a big-endian u32 byte length followed by JSON
(up to 8 MiB input, 32 KiB output). Panels have no HTTP credentials or port.
Each invocation runs in a fresh instance. Keep the handler stateless.
The [ABI reference](../README.md#preview-abi-1) describes the snapshot and commands.

## Panel contract

The app requests a panel via authenticated POST to `/api/extensions` with
`{"action":"panel","id":"example.count","language":"en"}` on Server or an
equivalent engine command on Desktop. The guest sees `input.request.method`
equal to `ui.panel` and `input.request.language` equal to `en` or `ru`.
Treat other JSON RPC calls as untrusted input. The read-only permission
includes paths and names of all downloads.

Return a plain-text title and 1–16 rows. Each row has a label, a value and
optional integer progress from 0 to 100. Text fields must be nonblank,
free of control characters and at most 256 UTF-8 bytes each. Unknown fields
are rejected. The response limit is 32 KiB and the timeout is three seconds.
The SDK provides `Panel`, `Row` and `Panel::valid` for preflight checks.
## Playback

See [Media Player](../media-player/src/lib.rs) for a working playlist.
Set `"media": true` alongside `"panel": true` in a read-only JSON manifest.
The client supplies `input.request.media` with up to 16 entries per page.
Each contains a display name, size in bytes and MIME type. Return a row with
`media` set to the zero-based index in this array to make it playable. The
client resolves indices against that same snapshot. Guests cannot supply
playback paths or URLs. A missing or null index creates a text-only row.

The panel API accepts an optional zero-based `page` and returns `page`,
`more` and `tracks`. Each track binds a row number to a short-lived URL and
MIME type. Keep URLs private. See [playback setup](../README.md#media-player).

## Sidebar sections

Declare up to eight entries in the optional top-level `sidebar` array of
a read-only JSON panel manifest. The app preserves array order and shows
the entries only while that package is enabled and running.

```json
{
  "id": "example.library",
  "abi": 1,
  "transport": "json",
  "route": "/library",
  "permissions": ["torrents.read"],
  "panel": true,
  "media": true,
  "sidebar": [
    {"id":"films","title":{"en":"Movies","ru":"Фильмы"},"icon":"film","view":"video"},
    {"id":"albums","title":{"en":"Albums","ru":"Альбомы"},"icon":"music","view":"audio"},
    {"id":"overview","title":{"en":"Overview"},"icon":"chart","view":"panel"}
  ]
}
```

- Section IDs are unique per package and use 1–48 ASCII letters, digits,
  underscores or hyphens. The client identifies a section by package and ID.
- Titles are plain text up to 40 characters. English is required and is the
  fallback for a missing Russian translation.
- Icons come from the client palette of `film`, `music`, `list`, `chart`,
  `folder`, `star`, `puzzle`, `brush_cleaning`, `layout_dashboard`, `chart_pie`,
  `trending_up` and `folder_input`.
- The default `panel` view renders text and progress rows. The `audio` and
  `video` card views require `media: true` and receive the corresponding
  filtered catalog. All three use the same ABI.
- Branch on `input.request.section` in the guest. The combined settings panel
  receives null. The host also passes `page` and `language`. The client sends
  `{"action":"panel","id":"example.library","section":"albums","language":"en","page":0}`.
  An unknown section is rejected before the guest runs.

Rebuild and install the new package after editing a manifest. Existing packages
without sidebar entries keep their settings panel. See [the Rust schema](src/sidebar.rs).


For each visible track with `has_cover`, load `{track.url}/cover` on demand
on Server. The thumbnail endpoint returns a JPEG or 404. Page numbers remain
an internal transport mechanism. Clients append results while scrolling and
reuse a track URL for the lifetime of the grant.

## Statistics panels

See [Disk Analyzer](../disk-analyzer/src/lib.rs) and
[Ratio Monitor](../ratio-monitor/src/lib.rs) for ranked panels. The snapshot
includes `size`, `done`, `sent` and `received` in bytes for each torrent.
A read-only panel can declare `"file_types": true` to receive a top-level
`file_types` map of lowercase file extensions to summed verified bytes.
Missing suffixes, suffixes outside 1–16 ASCII letters or digits and excess
types beyond the 1024-key budget use the empty key. This optional summary
uses torrent metadata and piece progress. It does not scan directories.
