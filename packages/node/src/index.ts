/* global FileList */
import path from 'path'
import type { Readable } from 'node:stream'

import parallel from 'run-parallel'
import { concat } from 'uint8-util'
import SimplePeerLite from '@thaunknown/simple-peer/lite.js'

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
  static readonly WEBRTC_SUPPORT: boolean = SimplePeerLite.WEBRTC_SUPPORT
  static readonly UTP_SUPPORT: boolean = ConnPool.UTP_SUPPORT
  static readonly VERSION: string = VERSION

  constructor(opts: ZTorrentNodeOpts = {}) {
    const platform = createNodePlatformAdapter(opts.tcpHost)
    super({
      ...opts,
      platform,
    })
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

    const onTorrent = (torrent: Torrent) => {
      const tasks: Array<(cb: (err?: Error | null) => void) => void> = [
        (cb) => {
          if (isFilePath || opts.preloadedStore) return cb()
          if (!opts.streams) return cb(new Error('Missing seed streams'))
          torrent.load(opts.streams).then(() => cb(), cb)
        },
      ]
      if (this.dht && !torrent.private) {
        tasks.push((cb) => {
          torrent.once('dhtAnnounce', () => cb())
        })
      }
      parallel(tasks, (err?: Error | null) => {
        if (this.destroyed) return
        if (err) return torrent.destroyWithError(err)
        if (typeof seedCallback === 'function') seedCallback(torrent)
        torrent.emit('seed')
        this.emit('seed', torrent)
      })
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

    parallel(
      items.map((item) => async (cb: (err?: Error | null, result?: unknown) => void) => {
        if (!opts.preloadedStore && isReadable(item)) {
          const chunks: Uint8Array[] = []
          try {
            for await (const chunk of item as unknown as AsyncIterable<Uint8Array>) {
              chunks.push(chunk)
            }
          } catch (err) {
            return cb(err as Error)
          }
          const buf = concat(chunks)
          const name = (item as { name?: string }).name
          if (name !== undefined) Object.assign(buf, { name })
          cb(undefined, buf)
        } else {
          cb(undefined, item)
        }
      }),
      (err: Error | null | undefined, inputResult: unknown[] | undefined) => {
        if (this.destroyed) return
        if (err) return torrent.destroyWithError(err)

        parseInput(inputResult as ParseInputInput, opts, (parseErr, files) => {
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
              void torrent.applyTorrentInput(torrentBuf)
            }
          })
        })
      }
    )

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
