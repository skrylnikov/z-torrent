import Debug from 'debug'
import { EventEmitter } from 'eventemitter3'
import { arr2hex } from 'uint8-util'

import { DHT } from '../dht/index.js'
import { LSD } from '../lsd/index.js'
import { Client } from '../tracker/client.js'

const debug = Debug('@z-torrent/node:discovery:discovery')

function isBrowserRuntime(): boolean {
  if (typeof process === 'undefined') return false
  return Boolean((process as { browser?: boolean }).browser)
}

function normalizeHexId(value: string | Uint8Array): string {
  if (typeof value === 'string') return value.toLowerCase()
  return arr2hex(value).toLowerCase()
}

export interface DiscoveryOptions {
  peerId: string | Uint8Array
  infoHash: string | Uint8Array
  /** BEP 52 hybrid: truncated v2 info-hash (40 hex) for second tracker/DHT swarm */
  infoHashV2Truncated?: string | Uint8Array
  port: number
  announce?: string[] | undefined
  intervalMs?: number
  tracker?: boolean | object
  dht?: boolean | DHT | object
  dhtPort?: number
  isSeed?: () => boolean
  lsd?: boolean
  userAgent?: string | undefined
}

export interface DHTPeer {
  host: string
  port: number | string
}

export class Discovery extends EventEmitter {
  peerId: string
  infoHash: string
  destroyed: boolean
  dht: DHT | null
  tracker: InstanceType<typeof Client> | null = null
  /** Second tracker client for BEP 52 hybrid (v2 truncated swarm). */
  trackerV2: InstanceType<typeof Client> | null = null
  lsd: LSD | null

  #port: number
  #infoHashV2Truncated: string | null
  #userAgent: string | undefined
  #announce: string[] | null
  #intervalMs: number
  #trackerOpts: object | null
  #isSeed: () => boolean
  #lastSeed = false
  #dhtAnnouncing: boolean
  #dhtTimeout: ReturnType<typeof setTimeout> | false
  #internalDHT: boolean

  #onWarning = (err: Error) => {
    this.emit('warning', err)
  }

  #onError = (err: Error) => {
    this.emit('error', err)
  }

  #onDHTPeer = (peer: DHTPeer, infoHash: Uint8Array) => {
    const id = normalizeHexId(infoHash)
    if (id !== this.infoHash && id !== this.#infoHashV2Truncated) return
    const host = peer.host.includes(':') ? `[${peer.host}]` : peer.host
    this.emit('peer', `${host}:${peer.port}`, 'dht', id === this.#infoHashV2Truncated)
  }

  #onDemand = (peer: string): void => {
    this.emit('demand', peer)
  }

  #onTrackerV2Peer = (peer: string): void => {
    this.emit('peer', peer, 'tracker', true)
  }

  #onTrackerPeer = (peer: string) => {
    this.emit('peer', peer, 'tracker')
  }

  #onTrackerAnnounce = (update?: { externalIp?: string }): void => {
    this.emit('trackerAnnounce', update?.externalIp)
  }

  #onLSDPeer = (peer: string, infoHash: Uint8Array) => {
    if (normalizeHexId(infoHash) !== this.infoHash) return
    this.emit('peer', peer, 'lsd')
  }

  constructor(opts: DiscoveryOptions) {
    super()

    if (!opts.peerId) throw new Error('Option `peerId` is required')
    if (!opts.infoHash) throw new Error('Option `infoHash` is required')
    if (!isBrowserRuntime() && !opts.port) throw new Error('Option `port` is required')

    this.peerId = normalizeHexId(opts.peerId)
    this.infoHash = normalizeHexId(opts.infoHash)
    this.#isSeed = opts.isSeed ?? (() => false)
    this.#port = opts.port
    this.#userAgent = opts.userAgent

    this.destroyed = false

    this.#announce = opts.announce || []
    this.#intervalMs = opts.intervalMs || 15 * 60 * 1000
    this.#trackerOpts = null
    this.#dhtAnnouncing = false
    this.#dhtTimeout = false
    this.#internalDHT = false
    this.#infoHashV2Truncated = opts.infoHashV2Truncated
      ? normalizeHexId(opts.infoHashV2Truncated)
      : null

    const createDHT = (port?: number, dhtOpts?: object): DHT => {
      const dht = new DHT(dhtOpts)
      dht.on('warning', this.#onWarning)
      dht.on('error', this.#onError)
      dht.listen(port)
      this.#internalDHT = true
      return dht
    }

    if (opts.tracker === false) {
      this.tracker = null
      this.trackerV2 = null
    } else if (opts.tracker && typeof opts.tracker === 'object') {
      this.#trackerOpts = Object.assign({}, opts.tracker)
      this.tracker = this.#createTracker(this.infoHash)
      this.trackerV2 = this.#infoHashV2Truncated
        ? this.#createTracker(this.#infoHashV2Truncated)
        : null
    } else {
      this.tracker = this.#createTracker(this.infoHash)
      this.trackerV2 = this.#infoHashV2Truncated
        ? this.#createTracker(this.#infoHashV2Truncated)
        : null
    }

    if (opts.dht === false || typeof DHT !== 'function') {
      this.dht = null
    } else if (opts.dht && typeof (opts.dht as DHT).addNode === 'function') {
      this.dht = opts.dht as DHT
    } else if (opts.dht && typeof opts.dht === 'object') {
      this.dht = createDHT(opts.dhtPort, opts.dht)
    } else {
      this.dht = createDHT(opts.dhtPort)
    }

    if (this.dht) {
      this.dht.on('peer', this.#onDHTPeer)
      this.#dhtAnnounce()
    }

    if (opts.lsd === false || typeof LSD !== 'function') {
      this.lsd = null
    } else {
      this.lsd = this.#createLSD()
    }
  }

  updatePort(port: number): void {
    if (port === this.#port) return
    this.#port = port

    if (this.dht) this.#dhtAnnounce()

    if (this.tracker) {
      this.tracker.stop()
      this.trackerV2?.stop()
      const v2h = this.#infoHashV2Truncated
      const recreate = (): void => {
        this.tracker = this.#createTracker(this.infoHash)
        this.trackerV2 = v2h ? this.#createTracker(v2h) : null
      }
      if (this.trackerV2) {
        this.trackerV2.destroy(() => {
          this.tracker!.destroy(() => recreate())
        })
      } else {
        this.tracker.destroy(() => recreate())
      }
    }
  }

  update(): void {
    this.tracker?.update()
    this.trackerV2?.update()
  }

  complete(opts?: object): void {
    if (this.tracker) {
      this.tracker.complete(opts)
    }
    this.trackerV2?.complete(opts)
    if (this.dht && !this.#lastSeed && this.#isSeed()) this.#dhtAnnounce()
  }

  destroy(cb?: () => void): void {
    if (this.destroyed) return
    this.destroyed = true

    if (this.#dhtTimeout !== false) {
      clearTimeout(this.#dhtTimeout)
      this.#dhtTimeout = false
    }

    const tasks: Promise<void>[] = []

    const destroyTracker = (t: InstanceType<typeof Client>) => {
      t.stop()
      t.removeListener('demand', this.#onDemand)
      t.removeListener('warning', this.#onWarning)
      t.removeListener('error', this.#onError)
      t.removeListener('peer', this.#onTrackerPeer)
      t.removeListener('peer', this.#onTrackerV2Peer)
      t.removeListener('update', this.#onTrackerAnnounce)
      tasks.push(
        new Promise<void>((resolve, reject) =>
          t.destroy((err?: Error | null) => (err ? reject(err) : resolve()))
        )
      )
    }

    if (this.tracker) {
      destroyTracker(this.tracker)
    }
    if (this.trackerV2) {
      destroyTracker(this.trackerV2)
    }

    if (this.dht) {
      this.dht.removeListener('peer', this.#onDHTPeer)
    }

    if (this.#internalDHT) {
      this.dht!.removeListener('warning', this.#onWarning)
      this.dht!.removeListener('error', this.#onError)
      tasks.push(new Promise<void>((resolve) => this.dht!.destroy(() => resolve())))
    }

    if (this.lsd) {
      this.lsd.removeListener('warning', this.#onWarning)
      this.lsd.removeListener('error', this.#onError)
      this.lsd.removeListener('peer', this.#onLSDPeer)
      tasks.push(new Promise<void>((resolve) => this.lsd!.destroy(() => resolve())))
    }

    void Promise.all(tasks).then(
      () => cb?.(),
      (err) => {
        this.emit('warning', err)
        cb?.()
      }
    )

    this.dht = null
    this.tracker = null
    this.trackerV2 = null
    this.lsd = null
    this.#announce = null
  }

  #createTracker(infoHashHex: string): InstanceType<typeof Client> {
    const opts = Object.assign({}, this.#trackerOpts, {
      ...(this.#infoHashV2Truncated ? { library: false } : {}),
      infoHash: infoHashHex,
      announce: this.#announce ?? [],
      peerId: this.peerId,
      port: this.#port,
      userAgent: this.#userAgent,
    })

    const tracker = new Client(opts)
    tracker.on('trackerError', (err: Error) => this.emit('trackerError', err))
    tracker.on('demand', this.#onDemand)
    tracker.on('warning', this.#onWarning)
    tracker.on('error', this.#onError)
    tracker.on('peer', infoHashHex === this.infoHash ? this.#onTrackerPeer : this.#onTrackerV2Peer)
    tracker.on('update', this.#onTrackerAnnounce)
    tracker.setInterval(this.#intervalMs)
    tracker.start()
    return tracker
  }

  #dhtAnnounce(): void {
    if (this.#dhtAnnouncing) return
    debug('dht announce')

    this.#dhtAnnouncing = true
    const seed = this.#isSeed()
    this.#lastSeed = seed
    if (this.#dhtTimeout !== false) {
      clearTimeout(this.#dhtTimeout)
      this.#dhtTimeout = false
    }

    const afterAnnounce = (err?: Error | null) => {
      this.#dhtAnnouncing = false
      debug('dht announce complete')

      if (err) this.emit('warning', err)
      this.emit('dhtAnnounce')

      if (!this.destroyed) {
        if (!seed && this.#isSeed()) return this.#dhtAnnounce()
        const timer = setTimeout(
          () => {
            this.#dhtAnnounce()
          },
          this.#intervalMs + Math.floor((Math.random() * this.#intervalMs) / 5)
        )
        this.#dhtTimeout = timer
        if (typeof timer.unref === 'function') timer.unref()
      }
    }

    if (this.#infoHashV2Truncated) {
      this.dht!.announce(
        this.infoHash,
        this.#port,
        (err1?: Error | null) => {
          if (err1) this.emit('warning', err1)
          if (!this.destroyed)
            this.dht!.announce(this.#infoHashV2Truncated!, this.#port, afterAnnounce, { seed })
        },
        { seed }
      )
    } else {
      this.dht!.announce(this.infoHash, this.#port, afterAnnounce, { seed })
    }
  }

  #createLSD(): LSD {
    const opts = Object.assign(
      {},
      {
        infoHash: this.infoHash,
        peerId: this.peerId,
        port: this.#port,
      }
    )

    const lsd = new LSD(opts)
    lsd.on('warning', this.#onWarning)
    lsd.on('error', this.#onError)
    lsd.on('peer', this.#onLSDPeer)
    lsd.start()
    return lsd
  }
}
