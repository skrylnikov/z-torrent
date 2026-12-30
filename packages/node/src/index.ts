/* global FileList */
import { createHash } from 'node:crypto'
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
import { parseUpdateSource } from '@z-torrent/core/parse'

import {
  createTorrent,
  parseInput,
  type CreateTorrentOptions,
  type FileItem,
} from './create/index.js'
import type { DHT, DhtSample, DhtScrape, GetValue } from './dht/index.js'
import { decodeValue, encodeSigData } from './dht/codec.js'
import { updateValue, updateMagnet, verifyItem, type DhtPublication } from './dht/publication.js'
import { DhtPublisher } from './dht/publisher.js'
import { pinnedRevision, UpdateSubscriptions } from './dht/subscriptions.js'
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
  declare dht: DHT | null
  readonly engine = 'js' as const
  static readonly WEBRTC_SUPPORT: boolean = WEBRTC_SUPPORT
  static readonly UTP_SUPPORT: boolean = ConnPool.UTP_SUPPORT
  static readonly VERSION: string = VERSION

  readonly #updates = new Map<string, { seq: number; hash: string }>()

  readonly #publisher = new DhtPublisher(
    ({ bytes, signed, topic }, cas) => {
      const dht = this.dht
      if (!dht) throw new Error('DHT disabled')
      const v = decodeValue(bytes)
      if ('ih' in v) this.#checkPublic(v.ih.toString('hex'))
      return new Promise<number>((resolve, reject) => {
        dht.put(
          {
            v,
            ...((topic || 'ih' in v) && { topic: true }),
            ...(signed && {
              k: Buffer.from(signed.key, 'hex'),
              seq: signed.seq,
              sig: Buffer.from(signed.sig, 'hex'),
              ...(signed.salt && { salt: Buffer.from(signed.salt, 'hex') }),
              ...(cas !== undefined && { cas }),
            }),
          },
          (err, target, stored) => {
            if (err || !target || !stored) return reject(err ?? new Error('Update was not stored'))
            resolve(stored)
          }
        )
      })
    },
    async (hash, salt) => {
      const item = await this.#lookupItem(hash, Buffer.from(salt, 'hex'))
      if (!item?.sig || item.seq === undefined) return null
      return { seq: item.seq, sig: item.sig.toString('hex') }
    },
    (error) => this.emit('warning', error)
  )

  #lookupItem(target: string, salt: Buffer): Promise<GetValue | null> {
    const dht = this.dht
    if (!dht) throw new Error('DHT disabled')
    const options = { cache: false, verify: verifyItem, ...(salt.length ? { salt } : {}) }
    return new Promise((resolve, reject) =>
      dht.get(target, options, (err, value) => (err ? reject(err) : resolve(value)))
    )
  }

  /** Publish a complete bencoded BEP 44 value, optionally refreshing it hourly. */
  readonly dhtPut = this.#publisher.put

  /** Stop hourly refreshes by the DHT target returned from dhtPut or publishUpdate. */
  readonly stopRepublishing = this.#publisher.stop

  /** Publish a BEP 46 pointer using the v1 hash or the full hash for v2-only torrents. */
  async publishUpdate(
    hash: string,
    publication: DhtPublication
  ): Promise<{ hash: string; stored: number; magnet: string }> {
    if (!this.dht) throw new Error('DHT disabled')
    if (this.dht.readOnly) throw new Error('Cannot publish on a read-only DHT')
    this.#checkPublic(hash)
    const magnet = updateMagnet(publication)
    const result = await this.dhtPut(updateValue(hash), publication)
    return { ...result, magnet }
  }

  /** Resolve one signed BEP 46 revision without changing existing jobs. */
  async resolveUpdate(magnet: string): Promise<{ hash: string; seq: number; magnet: string }> {
    const source = parseUpdateSource(magnet)
    if (!source) throw new Error('Missing BEP 46 source')
    const key = Buffer.from(source.key, 'hex')
    const salt = Buffer.from(source.salt, 'hex')
    const target = createHash('sha1').update(key).update(salt).digest('hex')
    const item = await this.#lookupItem(target, salt)
    if (
      !item?.k?.equals(key) ||
      !item.sig ||
      item.seq === undefined ||
      item.seq < 0 ||
      !('ih' in item.v) ||
      !verifyItem(
        item.sig,
        encodeSigData({ v: item.v, seq: item.seq, ...(salt.length ? { salt } : {}) }),
        key
      )
    )
      throw new Error('No verified BEP 46 update found')
    return this.#revision(magnet, target, item.v.ih.toString('hex'), item.seq)
  }

  #revision(
    magnet: string,
    target: string,
    hash: string,
    seq: number
  ): { hash: string; seq: number; magnet: string } {
    this.#checkPublic(hash)
    const last = this.#updates.get(target)
    if (last && (seq < last.seq || (seq === last.seq && hash !== last.hash)))
      throw new Error('Stale or conflicting update')
    if (!last && this.#updates.size >= 1024) throw new Error('Update lookup limit reached')
    this.#updates.set(target, { hash, seq })
    return pinnedRevision(magnet, hash, seq)
  }

  readonly #subscriptions = new UpdateSubscriptions(this, (magnet, source, push) => {
    if (!this.dht || this.dht.readOnly) return
    const key = Buffer.from(source.key, 'hex')
    const salt = Buffer.from(source.salt, 'hex')
    const target = createHash('sha1').update(key).update(salt).digest('hex')
    return this.dht.subscribeTopic(key, salt, (hash, seq) => {
      try {
        push(this.#revision(magnet, target, hash, seq))
      } catch (error) {
        this.emit('warning', error)
      }
    })
  })

  /** Report the current BEP 46 revision and subsequent advances. Returns an unsubscribe function. */
  readonly subscribeUpdate = this.#subscriptions.subscribe

  /** Sample one BEP 51 node. A missing or unsupported reply returns null. */
  async dhtSample(addr: string, target?: string): Promise<DhtSample | null> {
    if (!this.dht) throw new Error('DHT disabled')
    return this.dht.sampleInfohashes(addr, target)
  }

  /** BEP 33 estimates for a public swarm, or null without usable responses. */
  async dhtScrape(hash: string): Promise<DhtScrape | null> {
    if (!this.dht) throw new Error('DHT disabled')
    this.#checkPublic(hash)
    return this.dht.scrape(hash)
  }

  #isPrivate(hash: string): boolean {
    const target = hash.toLowerCase().slice(0, 40)
    return this.torrents.some(
      (t) => t.private && (t.infoHash === target || t.infoHashV2?.slice(0, 40) === target)
    )
  }

  #checkPublic(hash: string): void {
    if (this.#isPrivate(hash)) throw new Error('Cannot use a private torrent via DHT')
  }

  constructor(opts: ZTorrentNodeOpts = {}) {
    const platform = createNodePlatformAdapter(opts.tcpHost)
    super({
      ...opts,
      platform,
    })
    if (this.dht) {
      this.dht.allowTopicUpdate = (target, hash, seq) => {
        const last = this.#updates.get(target)
        return (
          (!last || seq > last.seq || (seq === last.seq && hash === last.hash)) &&
          !this.#isPrivate(hash)
        )
      }
    }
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

  override shutdownWithError(err: Error | null, cb?: () => void): void {
    this.#publisher.close()
    this.#subscriptions.close()
    super.shutdownWithError(err, cb)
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
      if ((!isFilePath || (opts.feed && opts.store)) && !opts.preloadedStore) {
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
                const feedRoot = opts.feed ? await realpath(input) : undefined
                const seedPaths = feedRoot
                  ? files.map((file) => path.join(feedRoot, ...file.path!))
                  : await Promise.all(
                      files.map((file) =>
                        realpath(single ? input : path.join(input, ...file.path!))
                      )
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
