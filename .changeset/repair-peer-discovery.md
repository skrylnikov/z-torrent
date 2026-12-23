---
'@z-torrent/core': patch
'@z-torrent/node': patch
'@z-torrent/browser': patch
'@z-torrent/tracker': patch
'@z-torrent/ut-metadata': patch
---

Reuse existing torrents on duplicate adds, honor disabled DHT and peer blocklists, and restore magnet peer hints, file selection and peer discovery events.

Load native uTP separately from the Node.js bundle and fall back to TCP when unavailable. Isolate WebSocket tracker sessions by peer ID, handle delayed WebRTC offers and answers, and use the browser-compatible SHA-256 algorithm name for v2 metadata.

Preserve the requested pieces after a partial deselection, honor metadata cancellation during verification, propagate UDP tracker errors and support Node.js HTTP agents for tracker requests.
