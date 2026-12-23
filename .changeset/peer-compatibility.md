---
'@z-torrent/browser': patch
'@z-torrent/core': patch
'@z-torrent/create': patch
'@z-torrent/discovery': patch
'@z-torrent/node': patch
'@z-torrent/parse': patch
'@z-torrent/protocol': patch
'@z-torrent/tracker': patch
---

Fetch and verify v2 piece layers for magnets, validate hybrid file layouts and support both swarm IDs. Fix Fast cancellations, PE/MSE negotiation, private tracker failover, pending connection limits, uTP port reuse, tracker announces and HTTP byte ranges.

Bundle standalone browser dependencies, use the native WebSocket API for tracker signaling and advertise the size of verified v2 metadata in the first extension handshake.
