import { EventEmitter } from 'eventemitter3'
import { Transform } from 'streamx'
import debugFactory from 'debug'

import { arrayRemove } from '../utils/array.js'
import { pipeline } from './streamx-pipeline.js'
import Wire from '../protocol/index.js'
import type { TorrentWire } from './types.js'
import type { DHTInstance } from '../interfaces.js'

const CONNECT_TIMEOUT_TCP = 5_000
const CONNECT_TIMEOUT_UTP = 5_000
const CONNECT_TIMEOUT_WEBRTC = 15_000
const HANDSHAKE_TIMEOUT = 10_000

const TYPE_TCP_INCOMING = 'tcpIncoming'
const TYPE_TCP_OUTGOING = 'tcpOutgoing'
const TYPE_UTP_INCOMING = 'utpIncoming'
const TYPE_UTP_OUTGOING = 'utpOutgoing'
const TYPE_WEBRTC = 'webrtc'
const TYPE_WEBSEED = 'webSeed'

const SOURCE_MANUAL = 'manual'
const SOURCE_TRACKER = 'tracker'
const SOURCE_DHT = 'dht'
const SOURCE_LSD = 'lsd'
const SOURCE_UT_PEX = 'ut_pex'

const debug = debugFactory('@z-torrent/core:peer')

type PeerType = 'tcpIncoming' | 'tcpOutgoing' | 'utpIncoming' | 'utpOutgoing' | 'webrtc' | 'webSeed'
export interface PeerConnection {
  remoteAddress?: string | undefined
  remotePort?: number | undefined
  writableCorked?: number
  cork?(): void
  uncork?(): void
  once(event: 'connect' | 'close' | 'end' | 'finish', listener: () => void): void
  once(event: 'error', listener: (error: Error) => void): void
  on(event: 'error', listener: (error: Error) => void): void
  removeListener(event: 'connect' | 'close', listener: () => void): void
  removeListener(event: 'error', listener: (error: Error) => void): void
  unpipe?(): void
  destroy(): void
}

export interface WebPeerConnection extends PeerConnection {
  id: string
  connected?: boolean
  pc?: RTCPeerConnection
}

export type PeerSource = 'manual' | 'tracker' | 'dht' | 'lsd' | 'ut_pex'

export interface ThrottleGroups {
  down: { throttle: () => Transform }
  up: { throttle: () => Transform; readonly rate?: number }
}

interface PeerOptions {
  useV2?: boolean
  secure?: boolean
  connectTimeoutTcp?: number
  connectTimeoutUtp?: number
  connectTimeoutWebRtc?: number
  handshakeTimeout?: number
}

export interface PeerSwarm extends TorrentWire {
  destroyed: boolean
  infoHash: string
  infoHashV2?: string
  infoHashHash?: string
  infoHashV2Hash?: string
  private?: boolean
  client: { peerId: string; secure?: boolean; dht?: DHTInstance | null }
  handleWire(wire: Wire, addr?: string): void
  removePeer(id: string): void
}

export class Peer extends EventEmitter {
  id: string
  type: PeerType
  addr: string | null
  conn: PeerConnection | Wire | null
  swarm: PeerSwarm | null
  wire: Wire | null
  source: PeerSource | null
  throttleGroups: ThrottleGroups | null
  connected: boolean
  destroyed: boolean
  timeout: ReturnType<typeof setTimeout> | null
  retries: number
  dialResult: ((accepted: boolean) => void) | undefined
  connectTimeout!: ReturnType<typeof setTimeout> | null
  handshakeTimeout!: ReturnType<typeof setTimeout> | null
  _connectTimeoutTcp: number
  _connectTimeoutUtp: number
  _connectTimeoutWebRtc: number
  _handshakeTimeout: number
  sentPe1: boolean
  sentPe2: boolean
  sentPe3: boolean
  sentPe4: boolean
  sentHandshake: boolean
  readonly secure: boolean
  holepunch = false
  simultaneous?: Peer
  useV2 = false

  constructor(id: string, type: PeerType, opts: PeerOptions = {}) {
    super()

    this.id = id
    this.useV2 = opts.useV2 ?? false
    this.secure = opts.secure ?? false
    this.type = type

    debug('new %s Peer %s', type, id)

    this.addr = null
    this.conn = null
    this.swarm = null
    this.wire = null
    this.source = null
    this.throttleGroups = null

    this.connected = false
    this.destroyed = false
    this.timeout = null
    this.retries = 0
    this._connectTimeoutTcp = opts.connectTimeoutTcp ?? CONNECT_TIMEOUT_TCP
    this._connectTimeoutUtp = opts.connectTimeoutUtp ?? CONNECT_TIMEOUT_UTP
    this._connectTimeoutWebRtc = opts.connectTimeoutWebRtc ?? CONNECT_TIMEOUT_WEBRTC
    this._handshakeTimeout = opts.handshakeTimeout ?? HANDSHAKE_TIMEOUT

    this.sentPe1 = false
    this.sentPe2 = false
    this.sentPe3 = false
    this.sentPe4 = false
    this.sentHandshake = false
  }

  onConnect(): void {
    if (this.destroyed) return
    this.connected = true
    this.emit('connect')

    debug('Peer %s connected', this.id)

    clearTimeout(this.connectTimeout!)

    const conn = this.conn
    if (!conn) return
    conn.once('end', () => {
      this.destroy()
    })
    conn.once('close', () => {
      this.destroy()
    })
    conn.once('finish', () => {
      this.destroy()
    })
    const onError = (err: unknown): void =>
      this.destroy(err instanceof Error ? err : new Error(String(err)))
    conn.once('error', onError)

    const secure = this.swarm?.client.secure ?? this.secure
    const wire = (this.wire = new Wire(this.type, this.retries, secure))

    wire.once('end', () => {
      this.destroy()
    })
    wire.once('close', () => {
      this.destroy()
    })
    wire.once('finish', () => {
      this.destroy()
    })
    wire.once('error', (err: Error) => {
      this.destroy(err)
    })

    wire.once('pe1', () => {
      this.onPe1()
    })
    wire.once('pe2', () => {
      this.onPe2()
    })
    wire.once('pe3', (infoHashHash: string) => {
      this.onPe3(infoHashHash)
    })
    wire.once('pe4', () => {
      this.onPe4()
    })
    wire.once('handshake', (infoHash: string, peerId: string) => {
      this.onHandshake(infoHash, peerId)
    })
    this.startHandshakeTimeout()

    this.setThrottlePipes()

    if (this.swarm) {
      if (this.type === 'tcpOutgoing') {
        if (secure && this.retries === 0 && !this.sentPe1) this.sendPe1()
        else if (!this.sentHandshake) this.handshake()
      } else if (this.type !== 'tcpIncoming' && !this.sentHandshake) this.handshake()
    }
  }

  sendPe1(): void {
    this.wire!.sendPe1()
    this.sentPe1 = true
  }

  onPe1(): void {
    this.sendPe2()
  }

  sendPe2(): void {
    this.wire!.sendPe2()
    this.sentPe2 = true
  }

  onPe2(): void {
    this.sendPe3()
  }

  #handshakeHash(): string {
    return this.useV2 ? this.swarm!.infoHashV2!.slice(0, 40) : this.swarm!.infoHash
  }

  sendPe3(): void {
    void this.wire!.sendPe3(this.#handshakeHash()).catch((err: Error) => this.destroy(err))
    this.sentPe3 = true
  }

  onPe3(infoHashHash: string): void {
    if (this.swarm) {
      this.useV2 = this.swarm.infoHashV2Hash === infoHashHash
      if (!this.useV2 && this.swarm.infoHashHash !== infoHashHash) {
        return this.destroy(new Error('unexpected crypto handshake info hash for this swarm'))
      }
      this.sendPe4()
    }
  }

  sendPe4(): void {
    void this.wire!.sendPe4(this.#handshakeHash()).catch((err: Error) => this.destroy(err))
    this.sentPe4 = true
  }

  onPe4(): void {
    if (!this.sentHandshake) this.handshake()
  }

  clearPipes(): void {
    this.conn?.unpipe?.()
    this.wire?.unpipe?.()
  }

  setThrottlePipes(): void {
    const socket =
      (this.type === TYPE_TCP_INCOMING || this.type === TYPE_TCP_OUTGOING) &&
      !(this.conn instanceof Wire)
        ? this.conn
        : null
    const flush = (): void => socket?.uncork?.()
    pipeline(
      this.conn,
      this.throttleGroups!.down.throttle(),
      new Transform({
        transform: (
          chunk: Uint8Array,
          callback: (err: Error | null, data: Uint8Array) => void
        ): void => {
          this.emit('download', chunk.length)
          if (this.destroyed) return
          callback(null, chunk)
        },
      }),
      this.wire,
      this.throttleGroups!.up.throttle(),
      new Transform({
        transform: (
          chunk: Uint8Array,
          callback: (err: Error | null, data: Uint8Array) => void
        ): void => {
          this.emit('upload', chunk.length)
          if (this.destroyed) return
          if (socket?.writableCorked !== 0) return callback(null, chunk)

          // Let streamx forward the header and payload before flushing the TCP write.
          socket.cork?.()
          try {
            callback(null, chunk)
          } finally {
            queueMicrotask(flush)
          }
        },
      }),
      this.conn
    )
  }

  onHandshake(infoHash: string, peerId: string): void {
    if (!this.swarm) return
    if (this.destroyed) return

    if (this.swarm.destroyed) {
      return this.destroy(new Error('swarm already destroyed'))
    }
    this.useV2 = infoHash === this.swarm.infoHashV2?.slice(0, 40)
    this.wire!.v2Swarm = this.useV2
    if (!this.useV2 && infoHash !== this.swarm.infoHash) {
      return this.destroy(new Error('unexpected handshake info hash for this swarm'))
    }
    if (peerId === this.swarm.client.peerId) {
      return this.destroy(new Error('refusing to connect to ourselves'))
    }

    debug('Peer %s got handshake %s', this.id, infoHash)

    clearTimeout(this.handshakeTimeout!)

    this.retries = 0
    const complete = this.dialResult
    this.dialResult = undefined
    complete?.(true)
    if (this.destroyed || !this.swarm) return

    let addr = this.addr
    if (!addr && this.conn?.remoteAddress && this.conn.remotePort) {
      addr = `${this.conn.remoteAddress}:${this.conn.remotePort}`
    }
    if (!this.wire) return
    this.swarm.handleWire(this.wire, addr ?? undefined)

    if (!this.swarm || this.swarm.destroyed) return

    if (!this.sentHandshake) this.handshake()
  }

  handshake(): void {
    const opts = {
      dht: this.swarm!.private ? false : !!this.swarm!.client.dht,
      fast: true,
      v2: !!this.swarm!.infoHashV2 && this.#handshakeHash() !== this.swarm!.infoHashV2.slice(0, 40),
    }
    this.wire!.handshake(this.#handshakeHash(), this.swarm!.client.peerId, opts)
    this.sentHandshake = true
  }

  startConnectTimeout(): void {
    clearTimeout(this.connectTimeout!)

    const connectTimeoutValues: Record<string, number> = {
      webrtc: this._connectTimeoutWebRtc ?? CONNECT_TIMEOUT_WEBRTC,
      tcpOutgoing: this._connectTimeoutTcp ?? CONNECT_TIMEOUT_TCP,
      utpOutgoing: this._connectTimeoutUtp ?? CONNECT_TIMEOUT_UTP,
    }

    this.connectTimeout = setTimeout(() => {
      this.destroy(new Error('connect timeout'))
    }, connectTimeoutValues[this.type])
    this.connectTimeout?.unref?.()
  }

  startHandshakeTimeout(): void {
    clearTimeout(this.handshakeTimeout!)
    this.handshakeTimeout = setTimeout(() => {
      this.destroy(new Error('handshake timeout'))
    }, this._handshakeTimeout ?? HANDSHAKE_TIMEOUT)
    this.handshakeTimeout?.unref?.()
  }

  destroy(err?: Error, replaced = false): void {
    if (this.destroyed) return
    this.destroyed = true
    if (this.connected) this.emit('disconnect', err)
    this.connected = false

    debug('destroy %s %s (error: %s)', this.type, this.id, err && (err.message || err))

    clearTimeout(this.connectTimeout!)
    clearTimeout(this.handshakeTimeout!)

    const swarm = this.swarm
    const conn = this.conn
    const wire = this.wire

    this.swarm = null
    this.conn = null
    this.wire = null

    if (swarm && wire) {
      const index = swarm.wires.indexOf(wire)
      if (index >= 0) arrayRemove(swarm.wires, index)
    }
    if (conn) {
      conn.on('error', () => {})
      conn.destroy()
    }
    if (wire) wire.destroy()
    const complete = this.dialResult
    this.dialResult = undefined
    if (complete) complete(false)
    else if (!replaced) swarm?.removePeer(this.id)
  }

  static TYPE_TCP_INCOMING = TYPE_TCP_INCOMING
  static TYPE_TCP_OUTGOING = TYPE_TCP_OUTGOING
  static TYPE_UTP_INCOMING = TYPE_UTP_INCOMING
  static TYPE_UTP_OUTGOING = TYPE_UTP_OUTGOING
  static TYPE_WEBRTC = TYPE_WEBRTC
  static TYPE_WEBSEED = TYPE_WEBSEED

  static readonly SOURCE_MANUAL = SOURCE_MANUAL
  static readonly SOURCE_TRACKER = SOURCE_TRACKER
  static readonly SOURCE_DHT = SOURCE_DHT
  static readonly SOURCE_LSD = SOURCE_LSD
  static readonly SOURCE_UT_PEX = SOURCE_UT_PEX

  static createWebRTCPeer(
    conn: WebPeerConnection,
    swarm: PeerSwarm,
    throttleGroups: ThrottleGroups,
    source: PeerSource | null = null,
    opts: PeerOptions = {}
  ): Peer {
    const peer = new Peer(conn.id, 'webrtc', opts)
    peer.conn = conn
    peer.swarm = swarm
    peer.throttleGroups = throttleGroups
    peer.source = source

    if (conn.connected) {
      peer.onConnect()
    } else {
      const cleanup = () => {
        conn.removeListener('connect', onConnect)
        conn.removeListener('error', onError)
      }
      const onConnect = () => {
        cleanup()
        peer.onConnect()
      }
      const onError = (err: Error) => {
        cleanup()
        peer.destroy(err)
      }
      conn.once('connect', onConnect)
      conn.once('error', onError)

      if (conn.pc) {
        const pc = conn.pc
        pc.addEventListener('iceconnectionstatechange', () => {
          if (peer.destroyed) return
          const state = pc.iceConnectionState
          if (state === 'failed') {
            debug('ICE connection failed for peer %s, attempting restart', peer.id)
            try {
              pc.restartIce()
            } catch {
              peer.destroy(new Error('ICE connection failed and restartIce not supported'))
            }
          }
        })
      }

      peer.startConnectTimeout()
    }

    return peer
  }

  static createTCPIncomingPeer(
    conn: PeerConnection,
    throttleGroups: ThrottleGroups,
    opts: PeerOptions = {}
  ): Peer {
    return Peer._createIncomingPeer(conn, TYPE_TCP_INCOMING, throttleGroups, opts)
  }

  static createUTPIncomingPeer(
    conn: PeerConnection,
    throttleGroups: ThrottleGroups,
    opts: PeerOptions = {}
  ): Peer {
    return Peer._createIncomingPeer(conn, TYPE_UTP_INCOMING, throttleGroups, opts)
  }

  static createTCPOutgoingPeer(
    addr: string,
    swarm: PeerSwarm,
    throttleGroups: ThrottleGroups,
    source: PeerSource,
    opts: PeerOptions = {}
  ): Peer {
    return Peer._createOutgoingPeer(addr, swarm, TYPE_TCP_OUTGOING, throttleGroups, source, opts)
  }

  static createUTPOutgoingPeer(
    addr: string,
    swarm: PeerSwarm,
    throttleGroups: ThrottleGroups,
    source: PeerSource,
    opts: PeerOptions = {}
  ): Peer {
    return Peer._createOutgoingPeer(addr, swarm, TYPE_UTP_OUTGOING, throttleGroups, source, opts)
  }

  static _createIncomingPeer(
    conn: PeerConnection,
    type: PeerType,
    throttleGroups: ThrottleGroups,
    opts: PeerOptions = {}
  ): Peer {
    const addr = `${conn.remoteAddress}:${conn.remotePort}`
    const peer = new Peer(addr, type, opts)
    peer.conn = conn
    peer.addr = addr
    peer.throttleGroups = throttleGroups

    peer.onConnect()

    return peer
  }

  static _createOutgoingPeer(
    addr: string,
    swarm: PeerSwarm,
    type: PeerType,
    throttleGroups: ThrottleGroups,
    source: PeerSource | null = null,
    opts: PeerOptions = {}
  ): Peer {
    const peer = new Peer(addr, type, opts)
    peer.addr = addr
    peer.swarm = swarm
    peer.throttleGroups = throttleGroups
    peer.source = source

    return peer
  }

  static createWebSeedPeer(
    conn: Wire,
    id: string,
    swarm: PeerSwarm,
    throttleGroups: ThrottleGroups,
    opts: PeerOptions = {}
  ): Peer {
    const peer = new Peer(id, TYPE_WEBSEED, opts)

    peer.swarm = swarm
    peer.conn = conn
    peer.throttleGroups = throttleGroups

    peer.onConnect()

    return peer
  }
}
