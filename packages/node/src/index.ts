/* global FileList */
import { realpath } from 'node:fs/promises'
import path from 'node:path'
import type { Readable } from 'node:stream'

import { concat } from 'uint8-util'

import {
  ZTorrentCore,
  VERSION_STR,
  Torrent,
  type ZTorrentCoreOpts,
  type TorrentOpts,
} from '@z-torrent/core'

import {
  createTorrent,
  parseInput,
  type CreateTorrentOptions,
  type FileItem,
} from './create/index.js'
import type { TorrentClient } from './shared-client.js'
import { NativeClient, type NativeOptions } from './native-client.js'
import { createNodePlatformAdapter } from './platform.js'
import { NodeServer, type NodeServerOptions } from './lib/server.js'
import { ConnPool } from './lib/conn-pool.js'
import { WEBRTC_SUPPORT } from './tracker/client.js'
import VERSION from './version.js'

export { FileIterator, Torrent, Peer, RarityMap, WebConn, ServerBase, File } from '@z-torrent/core'

export type ZTorrentNodeOpts = Omit<ZTorrentCoreOpts, 'platform'> & {
  /** Local address for the incoming TCP listener. */
  tcpHost?: string
}

type SeedItem = string | Blob | Buffer | Readable

export type SeedOpts = TorrentOpts &
  CreateTorrentOptions & {
    /** Filled while seeding; elements match `FileItem.getStream` from parseInput */
    streams?: Array<NonNullable<FileItem['getStream']>>
  }

type ParseInputInput = Parameters<typeof parseInput>[0]

export class ZTorrent extends ZTorrentCore {
  readonly engine = 'js' as const
  static readonly WEBRTC_SUPPORT: boolean = WEBRTC_SUPPORT
  static readonly UTP_SUPPORT: boolean = ConnPool.UTP_SUPPORT
  static readonly VERSION: string = VERSION

  constructor(opts: ZTorrentNodeOpts = {}) {
    const platform = createNodePlatformAdapter(opts.tcpHost)
    super({
      ...opts,
      platform,
    })
    if (opts.utp && !this.utp) {
      queueMicrotask(() =>
        this.emit('warning', new Error('uTP unavailable. Check utp-native support or use TCP.'))
      )
    }
    if (!this.natTraversal && (opts.natUpnp || opts.natPmp)) {
      queueMicrotask(() =>
        this.emit(
          'warning',
          new Error('Install @silentbot1/nat-api to enable automatic port mapping')
        )
      )
    }
  }

  override createServer(options: NodeServerOptions = {}): NodeServer {
    const server = super.createServer(options)
    if (!(server instanceof NodeServer)) throw new Error('Expected Node HTTP server')
    return server
  }

  seed(input: SeedItem | FileList | SeedItem[], onseed?: (torrent: Torrent) => void): Torrent
  seed(
    input: SeedItem | FileList | SeedItem[],
    opts: SeedOpts,
    onseed?: (torrent: Torrent) => void
  ): Torrent
  seed(
    input: SeedItem | FileList | SeedItem[],
    optsOrOnseed?: SeedOpts | ((torrent: Torrent) => void),
    onseed?: (torrent: Torrent) => void
  ): Torrent {
    if (this.destroyed) throw new Error('client is destroyed')

    let opts: SeedOpts
    let seedCallback: ((torrent: Torrent) => void) | undefined
    if (typeof optsOrOnseed === 'function') {
      opts = {}
      seedCallback = optsOrOnseed
    } else {
      opts = optsOrOnseed ? { ...optsOrOnseed } : {}
      seedCallback = onseed
    }

    opts.skipVerify = true

    const isFilePath = typeof input === 'string'

    if (isFilePath) opts.path = path.dirname(input as string)
    if (!opts.createdBy) opts.createdBy = `Z-Torrent/${VERSION_STR}`

    const fail = (err: unknown): void => {
      if (!this.destroyed)
        torrent.destroyWithError(err instanceof Error ? err : new Error(String(err)))
    }

    const onTorrent = (torrent: Torrent) => {
      const tasks: Promise<void>[] = []
      if (this.dht && !torrent.private) {
        tasks.push(new Promise<void>((resolve) => torrent.once('dhtAnnounce', () => resolve())))
      }
      if (!isFilePath && !opts.preloadedStore) {
        if (!opts.streams) return torrent.destroyWithError(new Error('Missing seed streams'))
        tasks.push(torrent.load(opts.streams))
      }
      void Promise.all(tasks).then(() => {
        if (this.destroyed) return
        seedCallback?.(torrent)
        torrent.emit('seed')
        this.emit('seed', torrent)
      }, fail)
    }

    const torrent = this.add(null, opts, onTorrent)

    let items: SeedItem[]
    if (isFileList(input)) {
      items = Array.from(input as FileList)
    } else if (Array.isArray(input)) {
      items = input
    } else {
      items = [input as SeedItem]
    }

    const inputs = items.map(async (item) => {
      if (opts.preloadedStore || !isReadable(item)) return item
      const chunks: Uint8Array[] = []
      for await (const chunk of item as AsyncIterable<Uint8Array>) chunks.push(chunk)
      const buf = concat(chunks)
      const name = (item as { name?: string }).name
      if (name !== undefined) Object.assign(buf, { name })
      return buf
    })
    void Promise.all(inputs).then((inputResult) => {
      if (this.destroyed) return
      parseInput(inputResult as ParseInputInput, opts, (parseErr, files, single) => {
        if (this.destroyed) return
        if (parseErr) return torrent.destroyWithError(parseErr)
        if (!files) return torrent.destroyWithError(new Error('parseInput returned no files'))

        const streams: NonNullable<FileItem['getStream']>[] = []
        for (const file of files) {
          if (!file.getStream) return torrent.destroyWithError(new Error('Missing file stream'))
          streams.push(file.getStream)
        }
        opts.streams = streams

        createTorrent(inputResult as ParseInputInput, opts, async (createErr, torrentBuf) => {
          if (this.destroyed) return
          if (createErr) return torrent.destroyWithError(createErr)
          if (!torrentBuf)
            return torrent.destroyWithError(new Error('createTorrent returned no buffer'))

          const existingTorrent = await this.get(torrentBuf)
          if (existingTorrent) {
            console.warn('A torrent with the same id is already being seeded')
            if (this.torrents.includes(torrent)) {
              this.detachTorrent(torrent, null, () => {
                if (typeof seedCallback === 'function') seedCallback(existingTorrent)
              })
            } else if (typeof seedCallback === 'function') {
              seedCallback(existingTorrent)
            }
          } else {
            if (typeof input === 'string' && !opts.store && !opts.preloadedStore) {
              try {
                const seedPaths = await Promise.all(
                  files.map((file) => realpath(single ? input : path.join(input, ...file.path!)))
                )
                torrent.storeOpts = { ...torrent.storeOpts, seedPaths }
              } catch (error) {
                return fail(error)
              }
              if (this.destroyed || torrent.destroyed) return
            }
            void torrent.applyTorrentInput(torrentBuf)
          }
        })
      })
    }, fail)

    return torrent
  }
}

function isReadable(obj: unknown): boolean {
  return (
    typeof obj === 'object' && obj != null && typeof (obj as { pipe?: unknown }).pipe === 'function'
  )
}

function isFileList(obj: unknown): boolean {
  return typeof FileList !== 'undefined' && obj instanceof FileList
}

export type { TorrentClient, ClientFile, ClientTorrent } from './shared-client.js'
export type { DhtPublication } from './native-client.js'
export { NativeClient, type NativeOptions }
export { NativeSession } from './native-session.js'
export { NativeTorrent } from './native-torrent.js'
export { NativeFile } from './native-file.js'

export type ClientOptions = ZTorrentNodeOpts & {
  engine?: 'js' | 'rust'
  native?: NativeOptions
}

/** Create a Node client with the JS engine by default or the native Rust engine. */
export function createClient(options: ClientOptions & { engine: 'rust' }): NativeClient
export function createClient(options?: ClientOptions & { engine?: 'js' }): ZTorrent
export function createClient(options: ClientOptions): TorrentClient
export function createClient(options: ClientOptions = {}): TorrentClient {
  const { engine = 'js', native, ...opts } = options
  if (engine === 'rust') return new NativeClient(native ? { ...opts, native } : opts)
  if (engine !== 'js') throw new Error('Unknown torrent engine')
  return new ZTorrent(opts)
}
