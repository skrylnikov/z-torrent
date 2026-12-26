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

import { DHT } from './dht/index.js'
import { Discovery } from './discovery/index.js'
import { loadIPSet } from './load-ip-set.js'
import { ConnPool } from './lib/conn-pool.js'
import { NodeServer } from './lib/server.js'
import utp from './lib/utp.js'

let TMP: string
try {
  TMP = path.join(fs.statSync('/tmp') && '/tmp', 'z-torrent')
} catch {
  TMP = path.join(typeof os.tmpdir === 'function' ? os.tmpdir() : '/', 'z-torrent')
}

export function createNodePlatformAdapter(tcpHost?: string): PlatformAdapter {
  let pool: ConnPool | undefined
  return {
    defaultStore: FSChunkStore,
    tmpDir: TMP,
    fsConcurrency: cpus().length,
    utpSupport: ConnPool.UTP_SUPPORT,
    idleCallback: null,

    createConnPool(client) {
      pool = new ConnPool(client, tcpHost)
      return pool
    },

    createServer(client, opts) {
      return new NodeServer(client, opts)
    },

    createDHT(opts) {
      return new DHT(opts)
    },

    loadIPSet(blocklist, opts, cb) {
      loadIPSet(blocklist, opts, cb)
    },

    createNatTraversal(opts) {
      return new NatAPI(opts)
    },

    connectPeer(opts, type) {
      if (type === 'utp') {
        return (pool?.utpServer ?? utp)?.connect(opts.port, opts.host) ?? null
      }
      return net.connect(opts)
    },

    createDiscovery(opts: DiscoveryOptions) {
      return new Discovery(opts)
    },

    isBrowser: false,
  }
}
