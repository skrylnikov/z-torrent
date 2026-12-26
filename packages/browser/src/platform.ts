/**
 * Browser platform adapter for z-torrent-core.
 */

import { IDBChunkStore } from '@z-torrent/core/utils/idb-chunk-store'
import type { PlatformAdapter, DiscoveryOptions, ClientWithTorrents } from '@z-torrent/core'

import { BrowserServer, type BrowserServerOptions } from './lib/server.js'
import { BrowserDiscovery } from './lib/browser-discovery.js'

export function createBrowserPlatformAdapter(): PlatformAdapter {
  return {
    defaultStore: IDBChunkStore,
    tmpDir: '/',
    fsConcurrency: 2,
    utpSupport: false,
    idleCallback: null,

    createServer(client, opts) {
      return new BrowserServer(client as ClientWithTorrents, opts as BrowserServerOptions)
    },

    createDiscovery(opts: DiscoveryOptions) {
      return new BrowserDiscovery(opts)
    },

    isBrowser: true,
  }
}
