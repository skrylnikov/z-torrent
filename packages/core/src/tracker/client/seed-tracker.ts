import { publicAddress } from '../../utils/peer-address.js'
import type {
  AnnounceOptions,
  ScrapeOptions,
  SubTracker,
  TrackerClientOptions,
} from '../client-class.js'
import type { TrackerClientContext } from '../client-context.js'
import {
  WebSocketTracker,
  type AnnounceData,
  type PeerConstructor,
  type SocketFactory,
  type TrackerSocket,
} from './websocket-tracker.js'

/** Only replace equivalent endpoints. Never infer a session path from a passkey URL. */
export function libraryUrl(urls: string[], browser: boolean): string | undefined {
  const ws = urls.find((url) => /^wss?:\/\/[^/?#@\\]+$/.test(url))
  if (
    !ws ||
    (ws.startsWith('ws:') && typeof window !== 'undefined' && window.location.protocol === 'https:')
  )
    return
  if (browser && urls.length === 1) return ws
  if (urls.length === 2 && urls.includes(ws.replace(/^ws/, 'http') + '/announce')) return ws
  return undefined
}

export class SeedTracker {
  #ordinary: SubTracker[] | undefined
  #unsupported = false
  #session: LibrarySession | undefined
  #last: AnnounceOptions | undefined
  #interval: number | undefined
  #rtc: WebSocketTracker | undefined

  constructor(
    readonly client: TrackerClientContext,
    readonly url: string,
    private readonly Peer: PeerConstructor,
    readonly openSocket: SocketFactory | undefined,
    private readonly sessions: Map<string, LibrarySession>,
    readonly opts: TrackerClientOptions,
    private readonly build: () => SubTracker[]
  ) {}

  announce(opts: AnnounceOptions): void {
    if (opts.event === 'stopped' && !this.#ordinary) return this.destroy()
    if (opts.event === 'completed' && opts.left == null) opts = { ...opts, left: 0 }
    if (
      this.#unsupported ||
      opts.event === 'stopped' ||
      opts.event === 'paused' ||
      (opts.left !== 0 && opts.left !== '0') ||
      this.opts.canSeed?.() === false
    ) {
      if (this.#session) this.destroy()
      const start = !this.#ordinary && opts.event !== 'started'
      for (const tracker of (this.#ordinary ??= this.build())) {
        tracker.announce(opts)
        if (start) tracker.setInterval(this.#interval)
      }
      return
    }
    if (this.#ordinary) {
      for (const tracker of this.#ordinary) {
        tracker.announce({ ...opts, event: 'stopped' })
        tracker.destroy()
      }
      this.#ordinary = undefined
    }
    if (this.#session) return
    this.#last = opts
    const { peerId, port, localAddress } = this.client
    const key = JSON.stringify([
      this.url,
      peerId,
      port,
      localAddress,
      this.opts.utp,
      this.opts.uploadBps,
    ])
    let session = this.sessions.get(key)
    if (!session) {
      const pool = this.sessions
      session = new LibrarySession(() => pool.delete(key))
      this.sessions.set(key, session)
    }
    this.#session = session
    if (!session.add(this)) this.fail()
  }

  setInterval(ms?: number): void {
    this.#interval = ms
    for (const tracker of this.#ordinary ?? []) tracker.setInterval(ms)
  }

  scrape(opts: ScrapeOptions): void {
    if (this.#session) this.#session.scrape(this, opts)
    else for (const tracker of (this.#ordinary ??= this.build())) tracker.scrape(opts)
  }

  rtc(socket: TrackerSocket): WebSocketTracker {
    return (this.#rtc ??= new WebSocketTracker(this.client, this.url, this.Peer, undefined, socket))
  }

  disconnect(): void {
    this.#rtc?.destroy()
    this.#rtc = undefined
  }

  fail(): void {
    const last = this.#last
    this.destroy()
    this.#unsupported = true
    if (last) {
      this.announce(last)
      if (last.event === 'started') this.setInterval(this.#interval)
    }
  }

  destroy(cb?: (err?: Error | null) => void): void {
    if (this.#ordinary?.length) {
      let remaining = this.#ordinary.length
      let failure: Error | undefined
      for (const tracker of this.#ordinary)
        tracker.destroy((err) => {
          if (err) failure = err
          if (!--remaining) cb?.(failure)
        })
      return
    }
    this.disconnect()
    this.#session?.remove(this)
    this.#session = undefined
    this.#last = undefined
    cb?.()
  }
}

type Reply =
  | AnnounceData
  | { action: 'ready'; version: number; batch: number; heartbeat: number }
  | { action: 'ack'; op: number; count: number; failed?: number[] }
  | { action: 'demand'; info_hash: string; peer: string }
  | Parameters<WebSocketTracker['_onScrapeResponse']>[0]

export class LibrarySession {
  readonly #members = new Map<string, SeedTracker>()
  readonly #adds = new Set<SeedTracker>()
  readonly #removes = new Set<SeedTracker>()
  readonly #scrapes: [SeedTracker, ScrapeOptions][] = []
  #socket: TrackerSocket | undefined
  #batch = 0
  #inFlight: { op: number; seeds: SeedTracker[] } | undefined
  #deadline: ReturnType<typeof setTimeout> | undefined
  #timer: ReturnType<typeof setTimeout> | undefined
  #heartbeat: ReturnType<typeof setInterval> | undefined
  #alive = true
  #pingScrape = false

  constructor(private readonly dispose: () => void) {}

  add(seed: SeedTracker): boolean {
    const hash = seed.client.infoHashBinary
    if (this.#members.has(hash)) return false
    this.#members.set(hash, seed)
    this.#adds.add(seed)
    if (this.#members.size === 1) this.#connect()
    else this.#schedule()
    return true
  }

  remove(seed: SeedTracker): void {
    const hash = seed.client.infoHashBinary
    if (this.#members.get(hash) !== seed) return
    this.#members.delete(hash)
    for (let i = this.#scrapes.length - 1; i >= 0; i--) {
      if (this.#scrapes[i]![0] !== seed) continue
      if (i === 0 && this.#batch) this.#pingScrape = true
      this.#scrapes.splice(i, 1)
    }
    if (!this.#members.size) {
      this.dispose()
      this.#close()
    } else if (!this.#adds.delete(seed)) {
      this.#removes.add(seed)
      this.#schedule()
    }
  }

  #first(): SeedTracker {
    return this.#members.values().next().value!
  }

  #load(): number {
    return Math.max(0, Math.min(1_000_000, Math.floor(this.#first().opts.connections?.() ?? 0)))
  }

  #connect(): void {
    this.#timer = undefined
    const {
      url,
      openSocket,
      client: { localAddress },
    } = this.#first()
    let socket: TrackerSocket
    try {
      socket = openSocket ? openSocket(url, undefined, localAddress) : new WebSocket(url)
    } catch {
      return this.#fallback()
    }
    this.#socket = socket
    this.#deadline = setTimeout(() => this.#fallback(), 10000)
    socket.addEventListener('open', () => {
      if (socket !== this.#socket) return
      if (openSocket && !socket.sessionV1) return this.#fallback()
      const { opts, client } = this.#first()
      // v1 requires a nonzero port even for WebRTC-only sessions.
      socket.send(
        JSON.stringify({
          action: 'hello',
          version: 1,
          peer_id: client.peerIdBinary,
          port: openSocket ? client.port : 1,
          tcp: !!openSocket,
          utp: !!openSocket && opts.utp === true,
          streaming: true,
          upload_bps: opts.uploadBps ?? 0,
          connections: this.#load(),
        })
      )
    })
    socket.addEventListener('message', ({ data }) => {
      if (socket !== this.#socket) return
      if (typeof data !== 'string' || data.length > 65536) return this.#fallback()
      let msg: Reply
      try {
        msg = JSON.parse(data) as Reply
      } catch {
        return this.#fallback()
      }
      if (!msg || typeof msg.action !== 'string') return this.#fallback()
      this.#receive(socket, msg)
    })
    const lost = (): void => {
      if (socket !== this.#socket) return
      if (!this.#batch) return this.#fallback()
      this.#close()
      for (const seed of this.#members.values()) this.#adds.add(seed)
      this.#timer = setTimeout(() => this.#connect(), 1000)
    }
    socket.addEventListener('error', lost)
    socket.addEventListener('close', lost)
  }

  #close(): void {
    clearTimeout(this.#deadline)
    clearTimeout(this.#timer)
    clearInterval(this.#heartbeat)
    this.#batch = 0
    this.#inFlight = undefined
    this.#adds.clear()
    this.#removes.clear()
    this.#alive = true
    this.#pingScrape = false
    const socket = this.#socket
    this.#socket = undefined
    socket?.close()
    for (const seed of this.#members.values()) seed.disconnect()
  }

  #fallback(): void {
    this.#close()
    const requests = this.#scrapes.splice(0)
    for (const seed of this.#members.values()) seed.fail()
    for (const [seed, opts] of requests) seed.scrape(opts)
  }

  scrape(seed: SeedTracker, opts: ScrapeOptions): void {
    this.#scrapes.push([seed, opts])
    if (this.#batch && this.#scrapes.length === 1) this.#sendScrape()
  }

  #sendScrape(): void {
    const request = this.#scrapes[0]
    if (this.#socket && request && !this.#pingScrape)
      request[0].rtc(this.#socket).scrape(request[1])
  }

  #receive(socket: TrackerSocket, msg: Reply): void {
    if (!this.#batch) {
      if (
        msg.action !== 'ready' ||
        msg.version !== 1 ||
        !Number.isInteger(msg.batch) ||
        msg.batch < 1 ||
        !Number.isInteger(msg.heartbeat) ||
        msg.heartbeat < 1 ||
        msg.heartbeat > 60
      )
        return this.#fallback()
      clearTimeout(this.#deadline)
      this.#batch = Math.min(msg.batch, 2048)
      this.#heartbeat = setInterval(() => {
        if (!this.#alive || socket.readyState !== socket.OPEN) return socket.close()
        this.#alive = false
        if (socket.ping && socket.once) {
          const load = new Uint8Array(4)
          new DataView(load.buffer).setUint32(0, this.#load())
          socket.once('pong', () => {
            if (this.#socket === socket) this.#alive = true
          })
          socket.ping(load)
        } else {
          // Browser WebSocket has no ping API. One scrape keeps the whole session alive.
          if (!this.#scrapes.length) {
            this.#pingScrape = true
            socket.send(
              JSON.stringify({ action: 'scrape', info_hash: this.#first().client.infoHashBinary })
            )
          }
        }
      }, msg.heartbeat * 1000)
      this.#sendScrape()
      this.#schedule()
    } else if (msg.action === 'ack') {
      const frame = this.#inFlight
      if (
        !frame ||
        msg.op !== frame.op ||
        msg.count !== frame.seeds.length ||
        (msg.failed !== undefined &&
          (!Array.isArray(msg.failed) ||
            msg.failed.some((i) => !Number.isInteger(i) || i < 0 || i >= msg.count)))
      )
        return this.#fallback()
      clearTimeout(this.#deadline)
      this.#inFlight = undefined
      if (frame.op === 1) {
        const failed = new Set(msg.failed)
        frame.seeds.forEach((seed, i) => {
          if (this.#members.get(seed.client.infoHashBinary) !== seed) return
          if (failed.has(i)) seed.fail()
          else seed.client.emit('update', { announce: seed.url, infoHash: seed.client.infoHash })
        })
      }
      this.#flush()
    } else if (msg.action === 'scrape') {
      this.#alive = true
      const request = this.#pingScrape ? undefined : this.#scrapes.shift()
      this.#pingScrape = false
      if (request && this.#members.get(request[0].client.infoHashBinary) === request[0])
        request[0].rtc(socket)._onScrapeResponse(msg)
      this.#sendScrape()
    } else if (msg.action === 'demand' || msg.action === 'announce') {
      const seed = this.#members.get(msg.info_hash)
      if (!seed) return
      if (msg.action === 'demand') {
        if (!seed.openSocket || typeof msg.peer !== 'string' || msg.peer.length > 53) return
        const addr = /^(?:\[([a-fA-F0-9:.]+)\]|(\d{1,3}(?:\.\d{1,3}){3})):(\d{1,5})$/.exec(msg.peer)
        if (
          addr &&
          Number(addr[3]) > 0 &&
          Number(addr[3]) <= 65535 &&
          publicAddress(addr[1] ?? addr[2])
        )
          seed.client.emit('demand', msg.peer)
      } else if (
        (msg.offer || msg.candidate) &&
        typeof msg.peer_id === 'string' &&
        msg.peer_id.length === 20 &&
        typeof msg.offer_id === 'string' &&
        msg.offer_id.length > 0
      ) {
        seed.rtc(socket)._onAnnounceResponse({
          action: 'announce',
          info_hash: msg.info_hash,
          peer_id: msg.peer_id,
          offer_id: msg.offer_id,
          ...(msg.offer ? { offer: msg.offer } : { candidate: msg.candidate! }),
        })
      }
    }
  }

  #schedule(): void {
    if (!this.#batch || this.#timer || this.#inFlight) return
    this.#timer = setTimeout(() => {
      this.#timer = undefined
      this.#flush()
    }, 15)
  }

  #flush(): void {
    const socket = this.#socket
    if (!socket || socket.readyState !== socket.OPEN || this.#inFlight || !this.#batch) return
    const op = this.#removes.size ? 2 : 1
    const pending = op === 2 ? this.#removes : this.#adds
    if (!pending.size) return
    const frame = new Uint8Array(1 + Math.min(pending.size, this.#batch) * 20)
    frame[0] = op
    const seeds: SeedTracker[] = []
    for (const seed of pending) {
      pending.delete(seed)
      frame.set(seed.client.infoHashBuffer, 1 + seeds.length * 20)
      seeds.push(seed)
      if (seeds.length === this.#batch) break
    }
    this.#inFlight = { op, seeds }
    this.#deadline = setTimeout(() => this.#fallback(), 10000)
    socket.send(frame)
  }
}
