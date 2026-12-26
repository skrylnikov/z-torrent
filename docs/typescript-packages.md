# TypeScript package migration

The engine has three public ESM packages. If you already import the main Node or
browser client, keep that import. Install the package that owns each subpath
you import directly. For example, an app that uses both the Node client and
the parser should declare both dependencies.

```sh
npm install @z-torrent/node @z-torrent/core
```

```ts
import { parseTorrentSync } from '@z-torrent/core/parse'
import Wire from '@z-torrent/core/protocol'
import { DHT } from '@z-torrent/node/dht'
```

## Component imports

All names in the table use the `@z-torrent/` scope. Remove the old dependency
after migrating its imports. Subpaths are import names, not npm install targets.

| Previous name               | New import                                                                           |
| --------------------------- | ------------------------------------------------------------------------------------ |
| protocol                    | core/protocol                                                                        |
| parse                       | core/parse                                                                           |
| magnet                      | core/magnet                                                                          |
| merkle-tree                 | core/merkle-tree                                                                     |
| ut-metadata                 | core/ut-metadata                                                                     |
| ut-pex                      | core/ut-pex                                                                          |
| manifest (workspace)        | core/manifest                                                                        |
| utils, utils/*              | core/utils, core/utils/*                                                             |
| utils/load-ip-set           | node/load-ip-set                                                                     |
| create                      | node/create                                                                          |
| dht                         | node/dht                                                                             |
| lsd                         | node/lsd                                                                             |
| discovery                   | node/discovery                                                                       |
| tracker                     | node/tracker                                                                         |
| tracker/server              | node/tracker/server                                                                  |
| tracker/client in Node      | node/tracker/client                                                                  |
| tracker/client in a browser | browser/tracker                                                                      |
| tracker/websocket-tracker   | core/tracker (named WebSocketTracker, pass a Peer constructor as the third argument) |

For a browser tracker, use `import { Client } from '@z-torrent/browser/tracker'`.
The browser package supplies WebRTC. The Node package also provides HTTP and UDP
transports. The browser entry points `/standalone`, `/sw`, `/vite` and the Node
entry point `/native` remain available. Native bindings keep their own versions.

## Commands and releases

Install `@z-torrent/node` to run `create-torrent`, `parse-torrent` and
`bittorrent-tracker` through your package manager. Site publishing still uses
`@z-torrent/publish`. Embedded sites can install `@z-torrent/host-sdk` alone.

The three engine packages share a release version. The tools in `tools/` can
release independently. The private workspace in `tests/fixtures/` depends on
Core for parsing and runs the metadata integration tests.
