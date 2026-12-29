/**
 * Node.js platform adapter for z-torrent-core.
 */

import fs from 'fs'
import os from 'os'
import path from 'path'
import net from 'net'
import { createRequire } from 'node:module'

import type { DiscoveryOptions, NatTraversalInstance, PlatformAdapter } from '@z-torrent/core'

import { DHT } from './dht/index.js'
import { Discovery } from './discovery/index.js'
import { loadIPSet } from './load-ip-set.js'
import { ConnPool } from './lib/conn-pool.js'
import FileStore from './lib/file-store.js'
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
    defaultStore: FileStore,
    tmpDir: TMP,
    fsConcurrency: os.cpus().length,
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
      return new DHT(tcpHost && net.isIP(tcpHost) ? { bindAddress: tcpHost, ...opts } : opts)
    },

    loadIPSet(blocklist, opts, cb) {
      loadIPSet(blocklist, opts, cb)
    },

    createNatTraversal(opts) {
      const require = createRequire(import.meta.url)
      let entry: string
      try {
        entry = require.resolve('@silentbot1/nat-api')
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === 'MODULE_NOT_FOUND') return null
        throw error
      }
      const { default: NatAPI } = require(entry) as {
        default: new (options: Record<string, unknown>) => NatTraversalInstance
      }
      return new NatAPI(opts)
    },

    connectPeer(opts, type) {
      if (type === 'utp') {
        return (pool?.utpServer ?? utp)?.connect(opts.port, opts.host) ?? null
      }
      return net.connect(opts)
    },

    createDiscovery(opts: DiscoveryOptions) {
      const localAddress = pool?.address()?.address
      if (opts.tracker === false || !localAddress || localAddress === '::')
        return new Discovery(opts)
      return new Discovery({
        ...opts,
        tracker: { ...(typeof opts.tracker === 'object' ? opts.tracker : {}), localAddress },
      })
    },

    isBrowser: false,
  }
}
