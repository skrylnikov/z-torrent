import { EventEmitter } from 'node:events'
import { constants } from 'node:fs'
import { copyFile, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { basename, join, resolve, sep } from 'node:path'
import { setImmediate } from 'node:timers/promises'

import type { TorrentOpts } from '@z-torrent/core'

import { updateValue, updateMagnet, type DhtPublication } from './dht/publication.js'
import { DhtPublisher } from './dht/publisher.js'
import { pinnedRevision, UpdateSubscriptions } from './dht/subscriptions.js'
import { NativeTopics, type NativeItemEvent } from './native-topics.js'
import type { DhtSample } from './dht/index.js'
import type { SeedOpts, ZTorrentNodeOpts } from './index.js'
import { NativeSession } from './native-session.js'
import { NativeTorrent, type Summary } from './native-torrent.js'

export type { DhtPublication } from './dht/publication.js'

export interface NativeOptions {
  root?: string
  addonPath?: string
  listen?: string
  state_dir?: string
  ram_bytes?: number
  cache_bytes?: number
  buffer_bytes?: number
  read_ahead_bytes?: number
  playback_bps?: number
  fast_resume?: boolean
  utp_fast_start?: boolean
  /** Experimental sender-side CUBIC to BBR transition. */
  utp_hybrid?: boolean
  webrtc?: boolean
  ice_servers?: string[]
  http_listen?: string
  http_origin?: string
  tcp_encryption?: 'off' | 'preferred' | 'required'
  ipv4_only?: boolean
  dht_bind?: string[]
  dht_read_only?: boolean
  tracker_dns_preferences?: boolean
  bootstrap?: string[]
  session_peer_limit?: number
  upload_slots?: number
  super_seed?: boolean
}

export type NativeClientOptions = ZTorrentNodeOpts & { native?: NativeOptions }
export type NativeAddOptions = TorrentOpts & { peers?: string[]; overwrite?: boolean }
type Callback = (torrent: NativeTorrent) => void
type Identifier = string | Uint8Array | NativeTorrent

function rate(n?: number): number | undefined {
  if (n == null || n === -1) return
  if (!Number.isInteger(n) || n < 16384 || n > 0xffffffff)
    throw new RangeError('Rust rate must be -1 or 16384..4294967295')
  return n
}

function hashes(uri: string): string[] {
  return new URLSearchParams(uri.slice(8))
    .getAll('xt')
    .map((value) => value.toLowerCase().replace(/^urn:(btih:|btmh:1220)/, ''))
}

/** Rust implementation of the Node client surface. */
export class NativeClient extends EventEmitter {
  readonly engine = 'rust'
  readonly #topics: NativeTopics | null
  readonly dht: Pick<NativeTopics, 'readOnly' | 'subscribeItem' | 'subscribeTopic'> | null
  readonly torrents: NativeTorrent[] = []
  torrentPort = 0
  ready = false
  listening = false
  destroyed = false
  #session?: NativeSession
  readonly #open: Promise<void>
  #root = ''
  #temporary: string | undefined
  #rateExpiry?: ReturnType<typeof setTimeout>
  #syncing = false
  #dirty = false
  #address: { address: string; port: number } | undefined
  #download: number | undefined
  #upload: number | undefined
  #cursor = 0
  #eventStats: boolean | undefined
  readonly #ram: boolean
  #jobs = new Set<Promise<void>>()

  constructor(options: NativeClientOptions = {}) {
    super()
    this.#ram = options.native?.ram_bytes !== undefined
    this.#topics =
      options.dht === false
        ? null
        : new NativeTopics(
            async () => {
              await this.#open
              return this.session
            },
            (error) => {
              if (!this.destroyed) this.emit('warning', error)
            },
            options.native?.dht_read_only === true
          )
    this.dht = this.#topics
    this.#open = this.#start(options)
    void this.#open.catch((error: unknown) => {
      if (!this.destroyed) this.emit('error', error)
    })
  }

  get session(): NativeSession {
    if (!this.#session) throw new Error('Wait for the ready event before accessing the session')
    return this.#session
  }

  async #start(opts: NativeClientOptions): Promise<void> {
    const { root, addonPath, ...settings } = opts.native ?? {}
    if (
      opts.blocklist ||
      opts.peerId ||
      opts.nodeId ||
      (typeof opts.tracker === 'object' &&
        Object.keys(opts.tracker).some((key) => key !== 'dnsPreferences')) ||
      typeof opts.dht === 'object'
    )
      throw new Error('Unsupported JS-specific network options on Rust client')
    if (settings.state_dir && !root) throw new Error('Persistent sessions require native.root')
    this.#download = rate(opts.downloadLimit)
    this.#upload = rate(opts.uploadLimit)
    this.#root = root ? resolve(root) : await mkdtemp(join(tmpdir(), 'zt-node-'))
    if (!root) this.#temporary = this.#root
    try {
      const host = opts.tcpHost ?? '0.0.0.0'
      this.#session = await NativeSession.open(
        {
          root: this.#root,
          listen: `${host.includes(':') && !host.startsWith('[') ? `[${host}]` : host}:${opts.torrentPort ?? 0}`,
          dht: opts.dht,
          dht_port: opts.dhtPort,
          trackers: typeof opts.tracker === 'object' ? true : opts.tracker,
          tracker_dns_preferences:
            typeof opts.tracker === 'object' ? opts.tracker.dnsPreferences : undefined,
          local_discovery: opts.lsd,
          ut_pex: opts.utPex,
          utp: opts.utp,
          upnp: opts.natUpnp,
          nat_pmp: opts.natPmp,
          web_seeds: opts.webSeeds,
          peer_limit: opts.maxConns,
          session_peer_limit: opts.sessionPeerLimit,
          tcp_encryption: opts.secure ? 'preferred' : undefined,
          download_bps: this.#download,
          upload_bps: this.#upload,
          ...settings,
        },
        addonPath
      )
      this.#root = await realpath(this.#root)
      const { listen, event_stats } = await this.session.call<{
        listen: string
        event_stats?: boolean
      }>({ op: 'info' })
      this.#eventStats = event_stats || undefined
      if (this.destroyed) return
      const colon = listen.lastIndexOf(':')
      this.torrentPort = Number(listen.slice(colon + 1))
      this.#address = {
        address: listen.slice(0, colon).replace(/^\[|\]$/g, ''),
        port: this.torrentPort,
      }
      this.listening = true
      this.emit('listening')
      if (settings.state_dir) {
        for (const job of await this.session.call<Summary[]>({ op: 'list' })) {
          const torrent = this.#newTorrent()
          await torrent.initialize(job.id, false)
        }
      }
      if (this.destroyed) return
      this.session.subscribe(() => this.#schedule())
      this.ready = true
      this.emit('ready')
      this.#schedule()
    } catch (error) {
      await this.#session?.close()
      await this.#cleanup()
      throw error
    }
  }

  async #cleanup(): Promise<void> {
    if (!this.#temporary) return
    const path = this.#temporary
    this.#temporary = undefined
    await rm(path, { recursive: true, force: true })
  }

  address(): { address: string; port: number } | null {
    return this.#address ?? null
  }
  get downloadSpeed(): number {
    return this.torrents.reduce((n, t) => n + t.downloadSpeed, 0)
  }
  get uploadSpeed(): number {
    return this.torrents.reduce((n, t) => n + t.uploadSpeed, 0)
  }
  get progress(): number {
    const active = this.torrents.filter((t) => t.progress !== 1)
    return (
      active.reduce((n, t) => n + t.downloaded, 0) / (active.reduce((n, t) => n + t.length, 0) || 1)
    )
  }
  get ratio(): number {
    return (
      this.torrents.reduce((n, t) => n + t.uploaded, 0) /
      (this.torrents.reduce((n, t) => n + t.received, 0) || 1)
    )
  }

  #schedule(): void {
    if (this.destroyed || (!this.#topics?.active && !this.torrents.some((t) => t.ready))) return
    if (this.#syncing) {
      this.#dirty = true
      return
    }
    this.#syncing = true
    void this.#sync()
      .catch((err: unknown) => {
        if (!this.destroyed) this.emit('error', err)
      })
      .finally(() => {
        this.#syncing = false
        if (this.#dirty) {
          this.#dirty = false
          this.#schedule()
        }
      })
  }

  async #sync(): Promise<void> {
    const page = await this.session.call<{
      torrents?: Pick<Summary, 'id' | 'stats'>[]
      cursor: number
      lost: number
      events: Array<{ id: number; type: string; addr?: string } | NativeItemEvent>
    }>({ op: 'events', after: this.#cursor, limit: 512, include_stats: this.#eventStats })
    if (this.destroyed) return
    this.#cursor = page.cursor
    const jobs = new Map(this.torrents.map((t) => [t.id, t]))
    if (page.lost) this.emit('warning', new Error('Missed ' + page.lost + ' native events'))
    for (const event of page.events) {
      if ('item' in event) {
        this.#topics?.receive(event)
        continue
      }
      const t = jobs.get(event.id)
      this.emit('nativeEvent', event)
      if (event.type === 'peer_connected') t?.emit('peer', event.addr)
    }
    if (this.destroyed || !jobs.size) return
    // Older native libraries return only the event journal.
    const list = page.torrents ?? (await this.session.call<Summary[]>({ op: 'list' }))
    if (this.destroyed) return
    for (const job of list) {
      const t = jobs.get(job.id)
      if (t?.ready && !t.destroyed) t.update(job.stats)
    }
    // Refresh once after the native meter's last 250 ms bucket expires.
    clearTimeout(this.#rateExpiry)
    if (!this.destroyed && (this.downloadSpeed || this.uploadSpeed)) {
      this.#rateExpiry = setTimeout(() => this.#schedule(), 1250).unref()
    }
  }

  #newTorrent(): NativeTorrent {
    if (this.destroyed) throw new Error('client is destroyed')
    const torrent = new NativeTorrent(this)
    this.torrents.push(torrent)
    this.emit('add', torrent)
    return torrent
  }

  #register(
    seeded: boolean,
    start: (torrent: NativeTorrent) => Promise<Summary>,
    callback?: Callback
  ): NativeTorrent {
    const t = this.#newTorrent()
    const run = async (): Promise<void> => {
      await this.#open
      if (t.destroyed) return
      const job = await start(t)
      if (this.destroyed) return
      const existing = this.torrents.find((item) => item.id === job.id)
      if (existing) {
        this.#detach(t)
        if (existing.ready) callback?.(existing)
        else if (callback) existing.once('ready', () => callback(existing))
        return
      }
      if (t.destroyed) {
        await this.session.call({ op: 'remove', id: job.id })
        return
      }
      await t.initialize(job.id, seeded, callback)
      this.#schedule()
    }
    const job = run()
      .catch((error: unknown) => {
        if (!t.destroyed && this.ready) {
          this.#detach(t)
          const target = t.listenerCount('error') ? t : this
          target.emit('error', error)
        }
      })
      .finally(() => this.#jobs.delete(job))
    this.#jobs.add(job)
    return t
  }

  add(
    input: string | Uint8Array,
    opts: NativeAddOptions | Callback = {},
    callback?: Callback
  ): NativeTorrent {
    const options = typeof opts === 'function' ? {} : opts
    return this.#register(
      false,
      async (t) => {
        if (options.private != null || options.skipVerify)
          throw new Error('Rust uses the metainfo privacy flag and verifies existing data')
        if (options.store || options.preloadedStore)
          throw new Error('Use native.ram_bytes or native.root for Rust storage')
        if (options.path && (await realpath(options.path)) !== this.#root)
          throw new Error('Set native.root to the download path')
        let payload: Uint8Array | undefined
        let magnet: string | undefined
        if (typeof input !== 'string') payload = input
        else if (input.startsWith('magnet:?')) magnet = input
        else if (/^[a-f0-9]{40}$/i.test(input)) magnet = 'magnet:?xt=urn:btih:' + input
        else payload = await readFile(input)
        if (magnet) {
          const ids = hashes(magnet)
          t.infoHashV2 = ids.find((x) => x.length === 64) ?? ''
          t.infoHash = ids.find((x) => x.length === 40) ?? t.infoHashV2.slice(0, 40)
          t.magnetURI = magnet
          if (t.infoHash) t.emit('infoHash', t.infoHash)
          await setImmediate()
          if (t.destroyed) throw new Error('Torrent is destroyed')
        }
        for (const addr of options.peers ?? []) t.addPeer(addr)
        const peers = [...t.pendingPeers]
        const job = await this.session.call<Summary>(
          {
            op: 'add',
            magnet,
            peers,
            only_files: options.deselect ? [] : undefined,
            paused: options.paused,
            strategy: options.strategy,
            url_list: options.urlList,
            overwrite: options.overwrite,
          },
          payload,
          90000
        )
        for (const addr of peers)
          if (!t.pendingPeers.has(addr))
            await this.session.call({ op: 'remove_peer', id: job.id, addr })
        for (const addr of t.pendingPeers)
          if (!peers.includes(addr)) await this.session.call({ op: 'add_peer', id: job.id, addr })
        return job
      },
      typeof opts === 'function' ? opts : callback
    )
  }

  seed(
    input: string | Uint8Array,
    opts: SeedOpts | Callback = {},
    callback?: Callback
  ): NativeTorrent {
    const options = typeof opts === 'function' ? {} : opts
    return this.#register(
      true,
      async () => {
        if (options.private || options.info?.['private'])
          throw new Error('Native private torrent creation is unsupported')
        if (options.store || options.preloadedStore || this.#ram)
          throw new Error('Native seed requires disk storage')
        const path = typeof input === 'string' ? await realpath(input) : undefined
        let source = path
        if (!source || !source.startsWith(this.#root + sep)) {
          if (options.feed) throw new Error('Feed directory must be inside native.root')
          const name = options.name ?? (path ? basename(path) : 'data')
          if (!name || basename(name) !== name || name === '.' || name === '..')
            throw new Error('Invalid seed name')
          const dir = await mkdtemp(join(this.#root, '.zt-seed-'))
          source = join(dir, name)
          if (typeof input === 'string')
            await copyFile(input, source, constants.COPYFILE_FICLONE | constants.COPYFILE_EXCL)
          else await writeFile(source, input, { flag: 'wx' })
        }
        return this.session.call<Summary>({
          op: 'seed',
          path: source,
          feed: options.feed,
          piece_length: options.pieceLength ?? (options.feed ? 16384 : undefined),
          version: options.protocolVersion,
          trackers:
            options.announceList?.flat() ??
            (typeof options.announce === 'string' ? [options.announce] : options.announce?.flat()),
          url_list: options.urlList,
        })
      },
      typeof opts === 'function' ? opts : callback
    )
  }

  /** Get a verified BEP 44 item. The target, salt and returned bencoded value are hex. */
  async dhtGet(
    hash: string,
    salt?: string
  ): Promise<{
    hash: string
    value: string
    key?: string
    salt?: string
    seq?: number
    sig?: string
  } | null> {
    await this.#open
    return this.session.call({ op: 'dht_get', hash, salt })
  }

  readonly #publisher = new DhtPublisher(
    async ({ bytes, signed, topic }, cas) => {
      await this.#open
      const result = await this.session.call<{ stored: number }>(
        { op: 'dht_put', ...signed, cas, ...(topic && { topic }) },
        bytes
      )
      return result.stored
    },
    (hash, salt) => this.dhtGet(hash, salt),
    (error) => this.emit('warning', error)
  )

  /** Publish a complete bencoded BEP 44 value, optionally refreshing it hourly. */
  readonly dhtPut = this.#publisher.put

  /** Stop hourly refreshes by the DHT target returned from dhtPut or publishUpdate. */
  readonly stopRepublishing = this.#publisher.stop

  /** Publish a BEP 46 pointer using the v1 hash or the full hash for v2-only torrents. */
  async publishUpdate(
    hash: string,
    publication: DhtPublication
  ): Promise<{ hash: string; stored: number; magnet: string }> {
    const result = await this.dhtPut(updateValue(hash), publication)
    const magnet = updateMagnet(publication)
    return { ...result, magnet }
  }

  /** Resolve the current verified BEP 46 version without changing the download queue. */
  async resolveUpdate(magnet: string): Promise<{ hash: string; seq: number; magnet: string }> {
    await this.#open
    return this.session.call({ op: 'resolve_update', magnet })
  }

  readonly #subscriptions = new UpdateSubscriptions(this, (magnet, source, push) => {
    if (!this.dht || this.dht.readOnly) return
    return this.dht.subscribeTopic(
      Buffer.from(source.key, 'hex'),
      Buffer.from(source.salt, 'hex'),
      (hash, seq) => {
        push(pinnedRevision(magnet, hash, seq))
      }
    )
  })

  /** Report the current BEP 46 revision and subsequent advances. Returns an unsubscribe function. */
  readonly subscribeUpdate = this.#subscriptions.subscribe

  /** Sample one BEP 51 node. A missing or unsupported reply returns null. */
  async dhtSample(addr: string, target?: string): Promise<DhtSample | null> {
    await this.#open
    return this.session.call({ op: 'dht_sample', addr, target })
  }

  /** BEP 33 estimates, or null when no node supplied valid filters. */
  async dhtScrape(
    hash: string
  ): Promise<{ seeds: number; peers: number; responses: number } | null> {
    await this.#open
    return this.session.call({ op: 'dht_scrape', hash })
  }

  /** BEP 48 HTTP tracker counters keyed by hexadecimal info hash. */
  async trackerScrape(
    announce: string,
    hashes: string[]
  ): Promise<
    Record<
      string,
      { complete: number; incomplete: number; downloaded: number; downloaders?: number }
    >
  > {
    await this.#open
    return this.session.call({ op: 'tracker_scrape', announce, hashes })
  }

  async get(input: Identifier): Promise<NativeTorrent | null> {
    if (input instanceof NativeTorrent) return this.torrents.includes(input) ? input : null
    await this.#open
    const ids =
      typeof input === 'string'
        ? input.startsWith('magnet:?')
          ? hashes(input)
          : [input.toLowerCase()]
        : [(await this.session.call<{ hash: string }>({ op: 'inspect' }, input)).hash]
    return (
      this.torrents.find(
        (t) =>
          !!t.infoHash &&
          (ids.includes(t.infoHash) || (!!t.infoHashV2 && ids.includes(t.infoHashV2)))
      ) ?? null
    )
  }

  #detach(t: NativeTorrent): void {
    if (t.destroyed) return
    t.destroyed = true
    this.torrents.splice(this.torrents.indexOf(t), 1)
    t.emit('close')
    this.emit('remove', t)
  }

  async remove(input: Identifier, callback?: () => void): Promise<void> {
    const t = await this.get(input)
    if (!t) throw new Error('Unknown torrent')
    if (t.id !== undefined) await this.session.call({ op: 'remove', id: t.id })
    this.#detach(t)
    callback?.()
  }

  throttleDownload(value: number): boolean {
    return this.#limit(value, true)
  }
  throttleUpload(value: number): boolean {
    return this.#limit(value, false)
  }
  #limit(value: number, down: boolean): boolean {
    if (this.destroyed) return false
    try {
      if (down) this.#download = rate(value)
      else this.#upload = rate(value)
    } catch {
      return false
    }
    void this.#open
      .then(() =>
        this.session.call({ op: 'limits', download_bps: this.#download, upload_bps: this.#upload })
      )
      .catch((err: unknown) => {
        if (!this.destroyed) this.emit('error', err)
      })
    return true
  }

  destroy(callback?: () => void): void {
    if (this.destroyed) throw new Error('client already destroyed')
    this.destroyed = true
    this.listening = false
    this.#address = undefined
    this.#topics?.close()
    this.#publisher.close()
    this.#subscriptions.close()
    clearTimeout(this.#rateExpiry)
    for (const t of this.torrents.slice()) this.#detach(t)
    const close = async (): Promise<void> => {
      await this.#open.catch(() => {})
      await this.#session?.close()
      await Promise.allSettled(this.#jobs)
      await this.#cleanup()
    }
    void close().then(
      () => callback?.(),
      (err: unknown) => this.emit('error', err)
    )
  }
}
