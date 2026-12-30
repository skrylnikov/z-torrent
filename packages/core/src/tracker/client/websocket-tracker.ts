import Debug from 'debug'
import { arr2text, arr2hex, hex2bin, bin2hex, randomBytes } from 'uint8-util'

import * as common from '../common.js'
import type { TrackerClientContext } from '../client-context.js'
import { Tracker } from './tracker.js'

const debug = Debug('@z-torrent/core:tracker:websocket-tracker')
type SocketData = Uint8Array | string
export interface TrackerSocket {
  sessionV1?: boolean
  ping?(data: Uint8Array): void
  once?(event: 'pong', listener: () => void): unknown
  readonly readyState: number
  readonly OPEN: number
  readonly CLOSED: number
  binaryType: string
  send(data: string | Uint8Array<ArrayBuffer>): void
  close(): void
  addEventListener(type: 'open' | 'close' | 'error', listener: () => void): void
  addEventListener(type: 'message', listener: (event: { data: unknown }) => void): void
}

export type SocketFactory = (url: string, agent: unknown, localAddress?: string) => TrackerSocket

interface PoolEntry {
  socket: TrackerSocket
  consumers: Set<WebSocketTracker>
  finish?: () => void
}

type Signal =
  | { type: 'offer' | 'answer'; sdp: string; candidate?: never }
  | { type?: 'candidate'; candidate: RTCIceCandidateInit; sdp?: never }
type Offer = { offer: Signal; offer_id: string }
type TrackerPeer = InstanceType<PeerConstructor> & {
  id?: string
  trackerTimeout?: ReturnType<typeof setTimeout>
}
export interface AnnounceData {
  action: 'announce'
  info_hash: string
  peer_id?: string
  offer_id?: string
  offer?: Signal
  answer?: Signal
  candidate?: Signal
  complete?: number
  interval?: number
  'min interval'?: number
  'tracker id'?: string
  'failure reason'?: string
  'warning message'?: string
}
interface ScrapeData {
  action: 'scrape'
  files?: Record<string, { complete: number; incomplete: number; downloaded: number }>
}

export class UnsupportedWebSocketProxyError extends Error {}

const socketPool = new Map<string, PoolEntry>()
const proxyPools = new WeakMap<object, Map<string, PoolEntry>>()
const RECONNECT_MINIMUM = 10 * 1000
const RECONNECT_MAXIMUM = 60 * 60 * 1000
const RECONNECT_VARIANCE = 5 * 60 * 1000
const OFFER_TIMEOUT = 50 * 1000
const TRICKLE_BUFFER_MS = 200

const INITIAL_NUMWANT = 3
const MAX_NUMWANT = 5

export interface PeerConstructor {
  readonly WEBRTC_SUPPORT: boolean
  new (options: Record<string, unknown>): {
    readonly destroyed?: boolean
    signal(data: Signal): void
    on(event: 'signal', listener: (signal: Signal) => void): unknown
    once(event: 'signal', listener: (signal: Signal) => void): unknown
    once(event: 'close', listener: () => void): unknown
    once(event: 'error', listener: (error: Error) => void): unknown
    once(event: 'connect', listener: () => void): unknown
    removeListener(event: 'error', listener: (error: Error) => void): unknown
    removeListener(event: 'connect', listener: () => void): unknown
    destroy(): unknown
  }
}

export class WebSocketTracker extends Tracker {
  peers: Record<string, TrackerPeer>
  _connectedPeers: Record<string, TrackerPeer>
  _peerPendingCandidates = new WeakMap<TrackerPeer, Signal[]>()
  _successfulConnections = 0
  socket: TrackerSocket | null
  reconnecting: boolean
  retries: number
  reconnectTimer: ReturnType<typeof setTimeout> | null
  expectingResponse: boolean
  _trackerId?: string
  readonly #pending: (() => void)[] = []
  override DEFAULT_ANNOUNCE_INTERVAL = 30 * 1000
  readonly _socketKey: string
  readonly #pool: Map<string, PoolEntry>
  readonly #agent: unknown

  constructor(
    client: TrackerClientContext,
    announceUrl: string,
    private readonly Peer: PeerConstructor,
    private readonly openSocket?: SocketFactory,
    sharedSocket?: TrackerSocket
  ) {
    super(client, announceUrl)
    const proxy = client.proxyOpts
    const agent = new URL(announceUrl).protocol === 'wss:' ? proxy?.httpsAgent : proxy?.httpAgent
    this.#agent = agent || proxy?.socksProxy
    if (this.#agent) {
      if (!openSocket || typeof this.#agent !== 'object')
        throw new UnsupportedWebSocketProxyError(
          'WebSocket proxy requires a compatible socket factory'
        )
      this.#pool = proxyPools.get(this.#agent) ?? new Map<string, PoolEntry>()
      proxyPools.set(this.#agent, this.#pool)
    } else this.#pool = socketPool
    this._socketKey = `${client.peerId}:${announceUrl}`
    debug('new websocket tracker %s', announceUrl)

    this.peers = {}
    this._connectedPeers = {}
    this.socket = null
    this.reconnecting = false
    this.retries = 0
    this.reconnectTimer = null
    this.expectingResponse = false
    if (sharedSocket) this.socket = sharedSocket
    else this._openSocket()
  }

  override announce(opts: { event?: string; numwant?: number; left?: number | string }): void {
    if (this.destroyed || this.reconnecting || !this.socket) return
    if (this.socket.readyState !== this.socket.OPEN) {
      this.#pending.push(() => this.announce(opts))
      return
    }
    const params = Object.assign({}, opts, {
      ...(this._trackerId ? { trackerid: this._trackerId } : {}),
      action: 'announce',
      info_hash: this.client.infoHashBinary,
      peer_id: this.client.peerIdBinary,
    })
    if (
      opts.event === 'stopped' ||
      opts.event === 'completed' ||
      opts.left === 0 ||
      opts.left === '0'
    ) {
      this._send(params)
    } else {
      const maxNumwant = this._successfulConnections > 0 ? MAX_NUMWANT : INITIAL_NUMWANT
      const rawNumwant = opts.numwant
      const effectiveNumwant =
        rawNumwant === undefined || Number.isNaN(rawNumwant) ? maxNumwant : rawNumwant
      const numwant = Math.min(effectiveNumwant, maxNumwant)
      this._generateOffers(numwant, (offers) => {
        this._send({ ...params, numwant, offers })
      })
    }
  }

  override scrape(opts: { infoHash?: string | string[] }): void {
    if (this.destroyed || this.reconnecting || !this.socket) return
    if (this.socket.readyState !== this.socket.OPEN) {
      this.#pending.push(() => this.scrape(opts))
      return
    }
    const infoHashes =
      Array.isArray(opts.infoHash) && opts.infoHash.length > 0
        ? opts.infoHash.map((infoHash: string) => hex2bin(infoHash))
        : (typeof opts.infoHash === 'string' && hex2bin(opts.infoHash)) ||
          this.client.infoHashBinary
    const params = {
      action: 'scrape',
      info_hash: infoHashes,
    }
    this._send(params)
  }

  override destroy(cb?: () => void): void {
    clearTimeout(this.reconnectTimer!)
    if (this.destroyed) return cb?.()
    this.destroyed = true
    clearInterval(this.interval!)
    for (const peer of Object.values(this.peers)) {
      clearTimeout(peer.trackerTimeout)
      peer.destroy()
    }
    this.peers = null!
    for (const peer of Object.values(this._connectedPeers)) {
      peer.destroy()
    }
    this._connectedPeers = null!
    this.#pending.length = 0
    this.socket = null
    const entry = this.#pool.get(this._socketKey)
    if (!entry || !entry.consumers.delete(this) || entry.consumers.size) return cb?.()
    this.#pool.delete(this._socketKey)
    const { socket } = entry
    const close = (): void => {
      if (socket.readyState !== socket.CLOSED) socket.close()
      cb?.()
    }
    if (!this.expectingResponse || socket.readyState !== socket.OPEN) return close()
    const timer = setTimeout(close, common.DESTROY_TIMEOUT)
    entry.finish = () => {
      clearTimeout(timer)
      close()
    }
  }

  _openSocket(): void {
    this.destroyed = false
    if (!this.peers) this.peers = {}
    if (!this._connectedPeers) this._connectedPeers = {}
    let entry = this.#pool.get(this._socketKey)
    if (!entry) {
      const socket: TrackerSocket = this.openSocket
        ? this.openSocket(this.announceUrl, this.#agent)
        : new WebSocket(this.announceUrl)
      socket.binaryType = 'arraybuffer'
      const consumers = new Set<WebSocketTracker>()
      const pooled: PoolEntry = { socket, consumers }
      socket.addEventListener('open', () => {
        for (const tracker of consumers) tracker._onSocketConnect()
      })
      socket.addEventListener('message', ({ data }) => {
        if (pooled.finish) return pooled.finish()
        const message = data instanceof ArrayBuffer ? new Uint8Array(data) : data
        if (typeof message !== 'string' && !(message instanceof Uint8Array)) return
        for (const tracker of consumers) tracker._onSocketData(message)
      })
      socket.addEventListener('error', () => {
        for (const tracker of consumers) {
          tracker._onSocketError(new Error('Error connecting to ' + tracker.announceUrl))
        }
      })
      socket.addEventListener('close', () => {
        if (pooled.finish) return pooled.finish()
        for (const tracker of consumers) tracker._onSocketClose()
      })
      entry = pooled
      this.#pool.set(this._socketKey, entry)
    }
    entry.consumers.add(this)
    this.socket = entry.socket
    if (this.socket.readyState === this.socket.OPEN) this._onSocketConnect()
  }

  _onSocketConnect(): void {
    if (this.destroyed) return
    for (const send of this.#pending.splice(0)) send()
    if (this.reconnecting) {
      this.reconnecting = false
      this.retries = 0
      this.announce(this.client.getDefaultAnnounceOpts())
    }
  }

  _onSocketData(data: SocketData): void {
    if (this.destroyed) return
    this.expectingResponse = false
    let parsed: AnnounceData | ScrapeData
    try {
      parsed = JSON.parse(typeof data === 'string' ? data : arr2text(data)) as
        | AnnounceData
        | ScrapeData
      if (
        !parsed ||
        typeof parsed !== 'object' ||
        (parsed.action === 'announce' && typeof parsed.info_hash !== 'string')
      ) {
        throw new Error('Invalid tracker response')
      }
    } catch {
      this.client.emit('warning', new Error('Invalid tracker response'))
      return
    }
    const action: string = parsed.action
    if (parsed.action === 'announce') {
      this._onAnnounceResponse(parsed)
    } else if (parsed.action === 'scrape') {
      this._onScrapeResponse(parsed)
    } else {
      this._onSocketError(new Error(`invalid action in WS response: ${action}`))
    }
  }

  _onAnnounceResponse(data: AnnounceData): void {
    if (data.info_hash !== this.client.infoHashBinary) {
      debug(
        'ignoring websocket data from %s for %s (looking for %s: reused socket)',
        this.announceUrl,
        bin2hex(data.info_hash),
        this.client.infoHash
      )
      return
    }
    if (data.peer_id && data.peer_id === this.client.peerIdBinary) return
    debug(
      'received %s from %s for %s',
      JSON.stringify(data),
      this.announceUrl,
      this.client.infoHash
    )
    const failure = data['failure reason']
    if (failure) {
      this.client.emit('trackerError', new Error(failure))
      this.client.emit('warning', new Error(failure))
      return
    }
    const warning = data['warning message']
    if (warning) this.client.emit('warning', new Error(warning))
    const interval = data.interval || data['min interval']
    if (interval) this.setInterval(interval * 1000)
    const trackerId = data['tracker id']
    if (trackerId) this._trackerId = trackerId
    if (data.complete != null) {
      const response = Object.assign({}, data, {
        announce: this.announceUrl,
        infoHash: bin2hex(data.info_hash),
      })
      this.client.emit('update', response)
    }
    if (data.offer && data.peer_id && data.offer_id) {
      debug('creating peer (from remote offer)')
      const peer = this._createPeer()
      peer.id = bin2hex(data.peer_id)
      const offerId = data.offer_id
      const remotePeerId = data.peer_id
      let initialAnswer: Signal | null = null
      const candidateLines: string[] = []
      let sent = false
      let bufferExpired = false

      const sendAnswer = () => {
        if (!initialAnswer?.sdp) return
        let sdp = initialAnswer.sdp.replace(/\r?\n$/, '')
        for (const line of candidateLines) {
          sdp += '\r\na=' + line
        }
        sdp += '\r\n'
        const answer = { ...initialAnswer, sdp }
        const params = {
          action: 'announce',
          info_hash: this.client.infoHashBinary,
          peer_id: this.client.peerIdBinary,
          ...(this._trackerId ? { trackerid: this._trackerId } : {}),
          to_peer_id: remotePeerId,
          answer,
          offer_id: offerId,
        }
        this._send(params)
      }

      const trySendAnswer = () => {
        if (sent || this.destroyed || !initialAnswer) return
        const hasSrflx = candidateLines.some((c) => c.includes('typ srflx'))
        if (hasSrflx || bufferExpired) {
          sent = true
          clearTimeout(timer)
          sendAnswer()
        }
      }

      const timer = setTimeout(() => {
        bufferExpired = true
        trySendAnswer()
      }, TRICKLE_BUFFER_MS)

      peer.once('signal', function onFirstSignal(answer: Signal) {
        if (answer.sdp) {
          initialAnswer = answer
          trySendAnswer()
        } else {
          peer.once('signal', onFirstSignal)
        }
      })

      peer.on('signal', (signal: Signal) => {
        if (signal.candidate) {
          if (signal.candidate.candidate) {
            candidateLines.push(signal.candidate.candidate)
          }
          if (sent) {
            this._sendCandidate(offerId, remotePeerId, signal)
          }
        }
      })

      peer.once('connect', () => {
        if (this._connectedPeers) delete this._connectedPeers[bin2hex(offerId)]
      })
      peer.once('close', () => {
        if (this._connectedPeers) delete this._connectedPeers[bin2hex(offerId)]
      })
      this._connectedPeers[bin2hex(offerId)] = peer
      this.client.emit('peer', peer)
      peer.signal(data.offer)
    }
    if (data.answer && data.peer_id && data.offer_id) {
      const answerId = data.offer_id
      const offerId = bin2hex(answerId)
      const peer = this.peers[offerId]
      if (peer) {
        peer.id = bin2hex(data.peer_id)
        this.client.emit('peer', peer)
        if (data.answer.type === 'offer') {
          debug('fixing incorrect answer.type "offer" -> "answer" from %s', bin2hex(data.peer_id))
          data.answer = Object.assign({}, data.answer, {
            type: 'answer',
            sdp: (data.answer.sdp as string).replace(/a=setup:actpass\r?\n/g, 'a=setup:active\r\n'),
          })
        }
        clearTimeout(peer.trackerTimeout)
        delete peer.trackerTimeout
        delete this.peers[offerId]
        const remotePeerId = data.peer_id
        peer.on('signal', (signal: Signal) => {
          if (signal.candidate) {
            this._sendCandidate(answerId, remotePeerId, signal)
          }
        })
        // Flush any ICE candidates that were buffered before remotePeerId was known
        if (this._peerPendingCandidates.has(peer)) {
          for (const signal of this._peerPendingCandidates.get(peer)!) {
            this._sendCandidate(answerId, remotePeerId, signal)
          }
          this._peerPendingCandidates.delete(peer)
        }
        peer.signal(data.answer)
        peer.once('connect', () => {
          if (this._connectedPeers) delete this._connectedPeers[offerId]
        })
        peer.once('close', () => {
          if (this._connectedPeers) delete this._connectedPeers[offerId]
        })
        this._connectedPeers[offerId] = peer
      } else {
        debug(`got unexpected answer: ${JSON.stringify(data.answer)}`)
      }
    }
    if (data.candidate && data.offer_id && data.peer_id) {
      const offerId = bin2hex(data.offer_id)
      const peer = this._connectedPeers[offerId]
      if (peer && !peer.destroyed) {
        debug('got ICE candidate from %s for offer %s', bin2hex(data.peer_id), offerId)
        peer.signal(data.candidate)
      } else {
        debug(
          'dropping ICE candidate: no peer for offer_id=%s from %s',
          offerId,
          bin2hex(data.peer_id)
        )
      }
    }
  }

  _sendCandidate(offerId: string, toPeerId: string, signal: Signal): void {
    this._send({
      action: 'announce',
      info_hash: this.client.infoHashBinary,
      peer_id: this.client.peerIdBinary,
      to_peer_id: toPeerId,
      offer_id: offerId,
      candidate: signal,
    })
  }

  _onScrapeResponse(data: ScrapeData): void {
    const files = data.files || {}
    const keys = Object.keys(files)
    if (keys.length === 0) {
      this.client.emit('warning', new Error('invalid scrape response'))
      return
    }
    keys.forEach((infoHash) => {
      const response = Object.assign({}, files[infoHash], {
        announce: this.announceUrl,
        infoHash: bin2hex(infoHash),
      })
      this.client.emit('scrape', response)
    })
  }

  _onSocketClose(): void {
    if (this.destroyed) return
    this.destroy()
    this._startReconnectTimer()
    this.client.emit('trackerError', new Error('Tracker socket closed'))
  }

  _onSocketError(err: Error): void {
    if (this.destroyed) return
    this.destroy()
    this._startReconnectTimer()
    this.client.emit('trackerError', err)
    this.client.emit('warning', err)
  }

  _startReconnectTimer(): void {
    const ms =
      Math.floor(Math.random() * RECONNECT_VARIANCE) +
      Math.min(Math.pow(2, this.retries) * RECONNECT_MINIMUM, RECONNECT_MAXIMUM)
    this.reconnecting = true
    clearTimeout(this.reconnectTimer!)
    this.reconnectTimer = setTimeout(() => {
      this.retries++
      this._openSocket()
    }, ms)
    if (this.reconnectTimer.unref) this.reconnectTimer.unref()
    debug('reconnecting socket in %s ms', ms)
  }

  _send(params: Record<string, unknown>): void {
    if (!this.socket || this.socket.readyState !== this.socket.OPEN) return
    this.expectingResponse = true
    const message = JSON.stringify(params)
    debug('send %s', message)
    this.socket.send(message)
  }

  _generateOffers(numwant: number, cb: (offers: Offer[]) => void): void {
    const generateOffer = (): void => {
      const offerId = arr2hex(randomBytes(20))
      debug('creating peer (from _generateOffers)')
      const peer = (this.peers[offerId] = this._createPeer({
        initiator: true,
      }))
      let initialOffer: Signal | null = null
      const candidateLines: string[] = []
      let sent = false
      let bufferExpired = false

      const timer = setTimeout(() => {
        bufferExpired = true
        trySend()
      }, TRICKLE_BUFFER_MS)

      const trySend = (): void => {
        if (sent || this.destroyed || !initialOffer) return
        const hasSrflx = candidateLines.some((c) => c.includes('typ srflx'))
        if (hasSrflx || bufferExpired) {
          sent = true
          clearTimeout(timer)
          sendOffer()
        }
      }

      peer.once('signal', function onFirstSignal(offer: Signal) {
        if (offer.sdp) {
          initialOffer = offer
          trySend()
        } else {
          peer.once('signal', onFirstSignal)
        }
      })

      peer.on('signal', (signal: Signal) => {
        if (signal.candidate && signal.candidate.candidate) {
          candidateLines.push(signal.candidate.candidate)
          if (!sent) {
            trySend()
          }
        }
        if (signal.candidate && sent) {
          if (!this._peerPendingCandidates.has(peer)) this._peerPendingCandidates.set(peer, [])
          this._peerPendingCandidates.get(peer)!.push(signal)
        }
      })

      function sendOffer() {
        if (!initialOffer?.sdp) return
        let sdp = initialOffer.sdp.replace(/\r?\n$/, '')
        for (const line of candidateLines) {
          sdp += '\r\na=' + line
        }
        sdp += '\r\n'
        const offer = { ...initialOffer, sdp }
        offers.push({ offer, offer_id: hex2bin(offerId) })
        checkDone()
      }

      peer.trackerTimeout = setTimeout(() => {
        debug('tracker timeout: destroying peer')
        delete peer.trackerTimeout
        delete this.peers[offerId]
        delete this._connectedPeers[offerId]
        peer.destroy()
      }, OFFER_TIMEOUT)
      if (peer.trackerTimeout.unref) peer.trackerTimeout.unref()
    }

    const offers: Offer[] = []
    debug('generating %s offers', numwant)
    for (let i = 0; i < numwant; ++i) {
      generateOffer()
    }
    checkDone()

    function checkDone() {
      if (offers.length === numwant) {
        debug('generated %s offers', numwant)
        cb(offers)
      }
    }
  }

  _createPeer(opts: { initiator?: boolean } = {}): TrackerPeer {
    const onError = (err: Error): void => {
      this.client.emit('warning', new Error(`Connection error: ${err.message}`))
      peer.destroy()
    }
    const onConnect = (): void => {
      this._successfulConnections++
      peer.removeListener('error', onError)
      peer.removeListener('connect', onConnect)
    }

    opts = Object.assign(
      {
        trickle: true,
        config: this.client.rtcConfig,
        wrtc: this.client.wrtc,
      },
      opts
    )
    const peer = new this.Peer(opts)
    peer.once('error', onError)
    peer.once('connect', onConnect)
    return peer
  }
}
