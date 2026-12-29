# Z-Torrent documentation

Start with the [local transfer example](get-started.md) to move a file between JavaScript and Rust without public trackers. The [protocol matrix](bep_support.md) compares Node JS, the native Rust session and the browser. These pages describe the repository checkout. For an installed release, use the same tag for the documentation, Node package and native library.

## Choose a client

| Goal                                  | Start here                                            | Reference                                     |
| ------------------------------------- | ----------------------------------------------------- | --------------------------------------------- |
| Download, stream or seed from Node.js | [Choose JS or Rust](../README.md#choosing-an-engine)  | [Client and torrent API](api.md)              |
| Play a torrent in a browser           | [WebRTC and service workers](../../browser/README.md) | [Player integrations](tutorials.md)           |
| Build a Tokio application             | [Rust client](../../../crates/engine/README.md)       | [Native session](../../../native/SESSION.md)  |
| Embed from another language           | [Native build](../../../native/README.md)             | [C header](../../../crates/engine/ztorrent.h) |
| Manage a local or remote queue        | [Desktop](../../../apps/desktop/README.md)            | [Server](../../../apps/server/README.md)      |

## Work with torrents

- [Create and sign metainfo](create/README.md), [parse a torrent](../../core/docs/parse/README.md) or [encode a magnet](../../core/docs/magnet/README.md).
- [Select files and withdraw pieces](bep_support.md#partial-downloads-and-piece-eviction). Check [v2 Merkle trees](../../core/docs/merkle-tree/README.md) and [wire extensions](../../core/docs/protocol/README.md).
- [Find peers](discovery/README.md) through [trackers](tracker/README.md), [DHT](dht/README.md) or [local discovery](lsd/README.md).
- [Follow signed updates](api.md#signed-torrent-updates), [publish a topic](api.md#signed-data-topics) or [open a distributed feed](api.md#distributed-torrent-feeds).

## Troubleshooting

See the [FAQ](faq.md), [sample torrents](free-torrents.md), [tested combinations and limitations](../../../docs/interop.md) and [debug logging](../../../README.md#debug-logs).
