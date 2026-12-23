/**
 * Node.js platform adapter for z-torrent-core.
 */

import fs from 'fs'
import os from 'os'
import path from 'path'
import net from 'net'

import NatAPI from '@silentbot1/nat-api'
import FSChunkStore from 'fs-chunk-store'
import cpus from 'cpus'

import type { DiscoveryOptions, PlatformAdapter } from '@z-torrent/core'
import { DHT } from '@z-torrent/dht'
import { Discovery } from '@z-torrent/discovery'
import { loadIPSet } from '@z-torrent/utils/load-ip-set'

import { ConnPool } from './lib/conn-pool.js'
import { NodeServer } from './lib/server.js'
import utp from './lib/utp.cjs'

let TMP: string
try {
  TMP = path.join(fs.statSync('/tmp') && '/tmp', 'z-torrent')
} catch {
  TMP = path.join(typeof os.tmpdir === 'function' ? os.tmpdir() : '/', 'z-torrent')
}

export function createNodePlatformAdapter(): PlatformAdapter {
  let pool: ConnPool | undefined
  return {
    defaultStore: FSChunkStore,
    tmpDir: TMP,
    fsConcurrency: cpus().length,
    utpSupport: ConnPool.UTP_SUPPORT,
    idleCallback: null,

    createConnPool(client) {
      pool = new ConnPool(client)
      return pool
    },

    createServer(client, opts) {
      return new NodeServer(client, opts)
    },

    createDHT(opts) {
      return new DHT(opts as any)
    },

    loadIPSet(blocklist, opts, cb) {
      loadIPSet(blocklist as Parameters<typeof loadIPSet>[0], opts as never, cb as never)
    },

    createNatTraversal(opts) {
      return new NatAPI(opts)
    },

    connectPeer(opts, type) {
      if (type === 'utp') {
        return (pool?.utpServer ?? utp).connect(opts.port, opts.host)
      }
      return net.connect(opts)
    },

    createDiscovery(opts: DiscoveryOptions) {
      return new Discovery({
        infoHash: opts.infoHash,
        infoHashV2Truncated: opts.infoHashV2Truncated,
        peerId: opts.peerId,
        port: opts.port,
        announce: opts.announce,
        dht: opts.dht,
        dhtPort: opts.dhtPort,
        lsd: opts.lsd,
        tracker: opts.tracker,
        userAgent: opts.userAgent,
        intervalMs: opts.intervalMs,
      })
    },

    isBrowser: false,
  }
}
