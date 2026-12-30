# Z-Torrent Server

Run the desktop Rust engine and a bilingual web dashboard in one container.
Choose English or Russian in Settings → Language or on the sign-in screen. Language changes apply immediately without signing out. The browser remembers the choice and sends it to the API via Accept-Language.
Axum serves the API and the Vite build of React, Nano Stores and Mantine.
The final image starts from scratch and includes the stripped server, web assets,
required shared libraries, dynamic loader and CA certificates. It runs without a
shell or package manager. Use docker compose logs torrent for diagnostics.

See the [Rust column of the protocol matrix](../../packages/node/docs/bep_support.md) for torrent, tracker and DHT support. The [native session reference](../../native/SESSION.md) describes the engine API. Some options, including BEP 34 DNS tracker preferences, are only available to applications that configure the session directly.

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

### µTP fast start

Enable **µTP fast start** in network settings and restart the server to shorten
initial ACK delays and use more of the send window during MTU discovery.
The option is off by default and requires µTP.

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

Set `ZT_DHT_BIND` to a comma-separated list of local IPs for [BEP 45](https://www.bittorrent.org/beps/bep_0045.html). In Docker use IPs assigned inside the container. Each IP gets a separate DHT socket and checkpoint. The server listens for torrent peers on IPv4, so IPv6 DHT sockets only participate in discovery and DHT traffic. Leave the variable empty for the default socket.

Enable the local DHT catalog in network settings by selecting 4, 16 or 64 MiB and restarting. It defaults to off. With DHT enabled, peers can see background metadata requests. Open DHT search to see new arrivals, entries added in the last hour and disk usage. Search by title or hash and choose Add to download a result. Eviction in `resume/catalog.db` prioritizes entries with zero reported peers and seeds, then unknown availability, then smaller swarms. Turning the catalog off preserves the file. See [catalog storage and privacy](../../native/SESSION.md#local-dht-catalog). The authenticated `POST /api/catalog` endpoint accepts a UTF-8 search string of up to 1024 bytes and returns at most ten entries. Use authenticated `POST /api/catalog/view` with the same input for statistics and up to 50 matches.

### Torrent RSS feeds

Use DHT search → Save RSS for a snapshot of up to 50 matching entries. For a live [BEP 36](https://www.bittorrent.org/beps/bep_0036.html) feed, request `GET /api/catalog.rss` with the usual Bearer authorization header. Only use a trusted reader that supports this header because the password grants access to the whole server. Keep it out of the URL.

`POST /api/catalog.rss` accepts the same UTF-8 search body as `/api/catalog/view`. Both methods return RSS 2.0 with the newest matching entries first. Each item uses the infohash as its GUID and a magnet link as its BitTorrent enclosure. The feed reads the local catalog only. A disabled or empty catalog produces an empty channel. Exported files contain torrent names and hashes and are outside the database quota.

### Creating a signed torrent

On a trusted HTTPS or localhost instance, choose **Create signed torrent** next to RSS. Select one local file, enter a publisher ID such as `org.example`, then select an X.509 certificate and its unencrypted RSA private key (PKCS#8 PEM). Optionally enter a public BEP 39 update URL. Your browser hashes and signs locally, then downloads a v1 torrent with the public certificate and BEP 35 RSA/SHA-256 signature. The app does not upload the input or key. Use Desktop for folders, hybrid or v2.

### Following feeds

Click RSS to enter a public RSS 2.0 URL, or choose Follow updates in a torrent's Overview when the publisher includes a BEP 39 URL. This sends the current torrent hash to the displayed host. RSS items and updates require confirmation by default. For signed BEP 39 subscriptions, compare the displayed SHA-256 certificate fingerprint with the publisher's fingerprint from an independent source before enabling auto-download. See [signature verification and limits](../../native/SESSION.md#torrent-signatures). The reader accepts public feeds without authentication, so the protected catalog endpoint above requires a separate reader with Bearer support.

Authenticated clients can submit the URL as plain text to `POST /api/torrents/rss` or opt in via `POST /api/torrents/{id}/follow`. Read `subscriptions` in `GET /api/torrents` and use `POST /api/subscriptions/{id}/{action}` with `check`, `take-<token>` or `unsubscribe`. See [subscription limits and privacy](../../native/SESSION.md#rss-and-url-subscriptions).

## Session files

Desktop and server use separate SQLite databases with the same schema.
Keep /data/resume/session.db on local storage. The database holds original
metainfo, options, traffic counters and checksummed piece maps. The first
launch imports legacy .ztstate, .torrent and .ztresume files once, leaving
them untouched. Older clients will see only that old queue. Back up the
whole volume before upgrading. The default DHT checkpoint is `/data/resume/dht.json`. With `ZT_DHT_BIND`, each IP uses its own `/data/resume/dht-<ip>.json` file (IPv6 colons become underscores).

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
