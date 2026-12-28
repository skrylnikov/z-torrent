# Z-Torrent Server

Run the desktop Rust engine and a bilingual web dashboard in one container.
Choose English or Russian in Settings → Language or on the sign-in screen. Language changes apply immediately without signing out. The browser remembers the choice and sends it to the API via Accept-Language.
Axum serves the API and the Vite build of React, Nano Stores and Mantine.
The final image starts from scratch and includes the stripped server, web assets,
required shared libraries, dynamic loader and CA certificates. It runs without a
shell or package manager. Use docker compose logs torrent for diagnostics.

## Docker Compose

Download the Compose file into a dedicated directory. No source checkout is required.
For an existing checkout, change into apps/server/ and skip the first two commands.

```sh
mkdir -p z-torrent-server && cd z-torrent-server
curl -fsSLO https://raw.githubusercontent.com/skrylnikov/z-torrent/main/apps/server/compose.yaml
(umask 077 && set -C && printf 'ZT_PASSWORD=%s\n' "$(openssl rand -hex 24)" > .env)
docker compose up -d
```

Open [the dashboard](http://127.0.0.1:8080) and enter the value after
`ZT_PASSWORD=` in `.env`. You can also supply your own password of at least
12 printable ASCII characters without spaces. The browser keeps it in memory
until logout or page reload. This is a single shared administrator account.

- The dashboard binds to loopback on the Docker host. For remote use, forward
  it with `ssh -L 8080:127.0.0.1:8080 user@host` or use an HTTPS reverse proxy.
  Allow 64 MiB uploads and a timeout above 120 seconds for magnet lookups.
  Keep access private. The engine can connect to addresses in torrent metadata.
- Port 51413 TCP and UDP accepts BitTorrent traffic. Forward it on the router
  if you want inbound connections behind NAT.
- The named volume holds both /data/resume and /data/downloads. To access
  files directly, replace `torrent-data:/data` with `/srv/z-torrent:/data`
  before first launch. Make that directory writable by UID/GID 1000.
  Keep the mount path stable and run one instance per data directory.
- Adding a .torrent or magnet starts downloading. Completed jobs seed until
  paused or removed. Removal keeps files. Existing payloads may prevent
  adding the same torrent again.
- Run `docker compose down` before backing up the entire volume. Avoid
  `down -v` as it deletes the named volume including downloads.
  Run `docker compose pull && docker compose up -d` to update the service.

## Dashboard

Double-click a row to open its file list. Select a row to inspect files, trackers, connections and upload diagnostics.
The folder button lists jobs in the queue. Select one to download verified
files through the authenticated API. Browsers without a file picker may
buffer the whole file before saving it.

Settings live in /data/settings.json. The accent, speed limits and destination
subfolder apply immediately to the dashboard, transfers and new jobs respectively.
Restart the container to apply network settings. If changing the listening
port, update the TCP and UDP mappings in compose.yaml and recreate the container.
Port forwarding inside a bridge network depends on the network topology.

### Interrupted magnet downloads

Direct magnet requests are journaled in session.db during metadata lookup.
After a restart the app retries interrupted lookups for the selected download
directory. Completed, failed and timed-out lookups leave the pending list.
The database may contain private tracker URLs from the original magnet.

### WebTorrent

New endpoints start with TCP and try µTP after 250 ms if needed.
For ten minutes, reconnects use handshake latency, failures and download speed
to choose the first transport. WebTorrent is enabled
by default and uses only WS/WSS trackers listed in the torrent or magnet.
Disable WebTorrent or trackers in settings and restart to stop signaling.
WebRTC can advertise local and public IPv4 addresses to peers. It queries
`stun:turn.z-torrent.xyz:3478` first and falls back to `stun:stun.cloudflare.com:3478`.
STUN servers see your source IP and port. TURN relaying is off by default.
Set `ZT_ICE_SERVERS` to an empty string for host candidates only, or replace
the defaults with whitespace-separated URLs such as `stun:stun.example.org:3478`
and `turn:user:password@turn.example.org:3478`. URL-encode credentials.

## Starting with an empty DHT table

If the standard bootstrap hosts are unreachable, the tracker has no peers
and DHT stays at zero, seed the first launch with known public contacts.
Use an existing desktop cache from a trusted device. For example, on macOS
run the following from apps/server/.

```sh
contacts=$(python3 dht-contacts.py "$HOME/Library/Application Support/z-torrent/resume/dht.json") &&
  ZT_DHT_CONTACTS="$contacts" docker compose up -d
```

Only a sample of public IPv4 endpoints is passed to the container. The
desktop identity and torrent history stay on the desktop. Once the server
has discovered nodes and saved its own dht.json (allow at least a minute),
run `docker compose up -d` again to drop the initial contacts.
You can also provide ZT_DHT_CONTACTS as a comma-separated list of up to
32 IP:port entries. This requires outbound UDP connectivity.

## Session files

Desktop and server use separate SQLite databases with the same schema.
Keep /data/resume/session.db on local storage. The database holds original
metainfo, options, traffic counters and checksummed piece maps. The first
launch imports legacy .ztstate, .torrent and .ztresume files once, leaving
them untouched. Older clients will see only that old queue. Back up the
whole volume before upgrading. DHT still uses /data/resume/dht.json.

The statistics view shows one minute of live rates. Totals start at migration
and include removed jobs. The ratio divides payload sent by payload received,
including unverified downloads. A seed with only uploads shows infinity.
Counters and changed piece maps are checkpointed every 15 seconds and on
clean shutdown. A crash can lose recent counters. Changed files and invalid
snapshots trigger verification on restart.

## Images and releases

The [GHCR package](https://github.com/skrylnikov/z-torrent/pkgs/container/z-torrent-server)
supports linux/amd64 and linux/arm64. Set ZT_VERSION in .env to a published
version such as 0.1.0 to pin it. The default latest follows stable releases.
Use edge for the main branch or sha-<full commit hash> for a particular build.

The docker-server workflow tests both architectures and the final scratch images.
Pull requests never publish. Push a server-vX.Y.Z tag matching the version in
apps/server/Cargo.toml to publish X.Y.Z and latest. Check anonymous access to GHCR
when publishing a new package. A manual run on main refreshes edge.

## Local development

To build the image from the repository, run this from apps/server/ with .env in place.

```sh
docker compose -f compose.yaml -f compose.build.yaml up -d --build
```

Run `bash apps/server/smoke.sh ztorrent-local:dev` from the repository root with
Docker, curl, jq and openssl installed to check a disposable instance.


Run from apps/server/ with the pinned Rust toolchain, Node 26 and pnpm 12.
The web app shares the repository’s pnpm workspace and lockfile. Rebuild after changing web sources.

```sh
(cd ../.. && pnpm install --frozen-lockfile && pnpm exec turbo run build typecheck --filter=@z-torrent/server-web)
cargo test --locked
ZT_PASSWORD="$(openssl rand -hex 24)"
export ZT_PASSWORD
cargo run --locked
```

Set your own ZT_PASSWORD in the shell for interactive use.
ZT_BIND defaults to 127.0.0.1:8080 and ZT_DATA defaults to ./data.
The API accepts an Authorization header with a Bearer token equal to the password.
GET /api/torrents returns the queue. POST raw bytes to /api/torrents/file or
a magnet URI to /api/torrents/magnet. POST to /api/torrents/{id}/{action}
with pause, resume or remove.

## Extensions

Open **Settings → Extensions** to install Transmission or import a local
`.zext`. See [Extension Host setup](../../extensions/README.md) for runtime
assets, permissions and Sonarr/Radarr configuration.
