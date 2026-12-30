# Z-Torrent Rust tracker

This standalone application keeps public swarms in memory. HTTP, UDP and WebTorrent share the same registry. The Node.js server library and existing Docker publishing workflow remain available.

## Run locally

From the repository root, use `PORT=8100 ZT_BIND=127.0.0.1 cargo run --release --locked --manifest-path apps/tracker/Cargo.toml`, or run `docker compose -f apps/tracker/compose.rust.yml up --build`. The Compose ports are loopback-only. The bare binary defaults to port 8000 on `::` with dual-stack sockets. TCP and UDP use the same port.

- HTTP GET `/announce` supports compact and dictionary replies. Use `/scrape?info_hash=...` for up to 256 binary IDs. Unbounded scrapes are disabled. The IP announce interval is ten minutes. Ordinary registrations expire after twenty minutes. Completed counts expire with idle swarms.
- UDP supports connect, announce and scrape for both address families. Source IP cookies expire after one to two minutes.
- WebTorrent uses `/` or `/announce` for JSON announce, offers, answers, ICE candidates and scrape. A later socket with the same peer ID can replace an older registration. Disconnect removes only the registrations still owned by that socket.
- POST `/v1/availability` takes a JSON array of 1–256 hexadecimal info hashes. A full v2 hash uses its first 20 bytes for lookup. Each original key maps to reported `seeds` and the subset supporting `webrtc`. Counts are hints, can include multiple endpoints per client and cannot establish reachability. Missing seeds can still be found via DHT.
- GET `/health` checks liveness. Scrape `/metrics` for inexpensive Prometheus counters and gauges. `/stats` and `/stats.json` scan the registry for peer and client totals. Only one snapshot can run at a time.

## Library sessions v1

The tracker advertises `X-ZTorrent-Session: 1` on WebSocket upgrades. Use the existing root URL or the dedicated `/v1/session` route. Send a text frame like the following. IDs in JSON encode each byte as the corresponding Unicode code point from 0 to 255.

```json
{
  "action": "hello",
  "version": 1,
  "peer_id": "-ZT0100-012345678901",
  "port": 51413,
  "tcp": true,
  "utp": true,
  "streaming": true,
  "upload_bps": 0,
  "connections": 0
}
```

Wait for `ready` version 1. Send binary frames with one opcode byte (1 add, 2 remove) followed by 1–2048 raw 20-byte swarm IDs. Each ordered JSON `ack` includes the opcode in `op`, input `count` and optionally a sorted array `failed` of zero-based rejected indices. Retry only failed IDs. A malformed binary frame closes the connection. Send a WebSocket ping every 30 seconds. A four-byte big-endian payload updates the active connection count. After 90 seconds of inactivity the server closes the session. Reconnect and resubmit the current set after any loss.

Only complete public seeds belong in a library session. A seed can answer WebTorrent offers with normal JSON signaling. IP announces can send up to two selected library seeds a `demand` message with `info_hash` and the reader's observed IP plus announced port in `peer`. The native engine accepts eligible public addresses subject to the existing peer budget and block list. NAT and firewall rules still apply. The tracker carries signaling only.

Limits per process are 100,000 WebSockets, 100,000 IDs per socket, 1,000 peers per swarm, 32 shards with 65,536 swarms and 200,000 registrations each. A full shard can reject new entries earlier than the aggregate limit. Messages are limited to 64 KiB with a 64-message outbound queue per socket. Monitor dropped messages and enforce connection and request rates at the network edge.

## Caddy deployment

Build from the repository root with `docker build --platform linux/amd64 -t ztorrent-tracker:rust-0.1.0 -f apps/tracker/Dockerfile.rust apps/tracker`. Transfer the exact image with `docker image save` and `docker image load`. [The production Compose file](compose.rust.prod.yml) expects that local image, a shared `caddy_network` and the proxy address supplied in `ZT_TRUSTED_PROXY`. Recheck that address whenever Caddy is recreated. The proxy serves HTTPS and WSS. Metrics and UDP remain internal to the Docker network. The Compose files raise the open-file soft limit to 131,072. Check it after container recreation. The production memory limit is 512 MiB. Size it for the expected peer population before attempting the million-swarm load test.

## Rollout and rollback

1. Test the separate port with a complete seed and a reader. Run a single registry per public endpoint. Splitting WebSocket and IP traffic between independent instances splits the swarm.
2. Terminate TLS at the existing proxy. Forward WebSocket upgrades and preserve the session header. Keep the idle timeout above 120 seconds. Set `ZT_TRUSTED_PROXY` only to the exact address of a proxy that overwrites or appends the actual client IP to X-Forwarded-For. The server uses the rightmost entry. Forward UDP directly with source IPs intact. Restrict metrics and stats to operators.
3. Switch HTTP, WebSocket and UDP together and drain old sockets so clients reconnect. In-memory state starts empty. Existing IP peers reappear at their next announce. Monitor registrations, dropped messages, memory and file descriptors.
4. Use a SideB build linked with the updated WebRTC-enabled engine for automatic batch registration. Set `SIDEB_TRACKER_AVAILABILITY=1` separately to let the wave rank remote SiftMesh results using the public tracker. This discloses candidate swarm IDs to the tracker. Leave it off to keep existing behavior.
5. For rollback, disable the SideB hint, route all protocols back to the Node.js server and close Rust sockets. The native engine falls back to ordinary announces when the extension header is absent.

## Reproduce the local checks

Build the Node.js workspace package and dependencies first with `pnpm run build --filter=@z-torrent/node`. The smoke script uses the built Node.js tracker client, Node.js 24+ and Unix `ps`. It spawns and stops its own loopback server.

```sh
cargo test --locked --manifest-path apps/tracker/Cargo.toml
cargo build --locked --manifest-path apps/tracker/Cargo.toml
ZT_SEED_COUNT=50000 cargo test --locked --manifest-path crates/engine/Cargo.toml --features sqlite,webrtc --test client tracker_session_serves_tcp_and_webrtc -- --ignored
cargo build --release --locked --manifest-path apps/tracker/Cargo.toml
ZT_SEED_COUNT=50000 node apps/tracker/smoke.mjs ./target/release/z-torrent-tracker
ZT_GROUPS=10 ZT_COPIES=5 ZT_SEED_COUNT=100000 node apps/tracker/smoke.mjs ./target/release/z-torrent-tracker
```

The engine test creates files, restarts the server, waits for registrations, reads the last torrent over TCP and WebRTC and removes one seed. The smoke script measures synthetic registration through the last ACK, samples server RSS and reports p95 for 100 sequential availability requests after registration. Those timings exclude file verification, TLS and WAN traffic.
