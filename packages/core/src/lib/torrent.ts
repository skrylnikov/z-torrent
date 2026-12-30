import { EventEmitter } from 'eventemitter3'
import debugFactory from 'debug'
import { arr2hex, hash } from 'uint8-util'

import { throughput } from './bandwidth.js'
import { BitField } from '../protocol/bitfield.js'
import { LtDontHave } from '../protocol/lt-donthave.js'
import { randomOrder } from '../utils/array.js'
import { joinStreams, type ByteStream } from '../utils/join-streams.js'
import { addrToIPPort } from '../utils/addr-ip-port.js'
import { Piece } from '../utils/piece.js'
import {
  parseTorrentMetadata,
  parseTorrentSync,
  parseUpdateSource,
  parseTorrent,
  toMagnetURI,
  toTorrentFile,
  remote,
} from '../parse/index.js'
import { createUtMetadata, type UtMetadata } from '../ut-metadata/index.js'
import { UtPex } from '../ut-pex/index.js'
import { BufferedStore, MemoryChunkStore } from './chunk-store.js'
import { writeChunks } from './store-iterator.js'
import { File } from './file.js'
import { Peer, type PeerSwarm, type PeerSource, type WebPeerConnection } from './peer.js'
import { RarityMap } from './rarity-map.js'
import { WebConn } from './webconn.js'
import { Selections, type SelectionItem } from '../selections.js'
import type { ChunkStore, ChunkStoreConstructor, Discovery } from '../interfaces.js'
import type { TorrentDestroyOpts } from '../client-types.js'
import type { TorrentFeed, V2FileLayoutEntry } from '../parse/index.js'
import type Wire from '../protocol/index.js'
import type { HashWirePayload } from '../protocol/index.js'
import { fetchPieceLayers, hashResponse } from './hash-exchange.js'
import { buildV2ExpectedPieceRoots } from './v2-piece-roots.js'
import type { TorrentWire, TorrentForFile } from './types.js'
import { related, reuseCandidates } from './reuse.js'
import { verifyPiece } from './piece-verification.js'
import { PeerBudget, type PeerDemand } from './peer-budget.js'
import { Holepunch } from './holepunch.js'
import { NEUTRAL_PRIORITY } from './peer-priority.js'
import { PeerConnector } from './peer-connector.js'
import { RequestScheduler } from './request-scheduler.js'
import { TorrentDiscovery } from './torrent-discovery.js'
import { SuperSeed } from './super-seed.js'
import { UploadSlots } from './upload-slots.js'
import type { ParsedTorrent, TorrentOpts, ZTorrentClient } from './torrent-types.js'

export type { ParsedTorrent, TorrentOpts, ZTorrentClient } from './torrent-types.js'

type PeerWire = Wire & {
  ut_metadata?: UtMetadata
  ut_pex?: UtPex
  lt_donthave?: LtDontHave
}

interface BlockRequest {
  index: number
  piece: Piece
  reservation: number
  started: number
  owner: PeerWire
  backup: PeerWire | undefined
}

function isWebPeer(value: unknown): value is WebPeerConnection {
  return (
    typeof value === 'object' &&
    value !== null &&
    'id' in value &&
    typeof value.id === 'string' &&
    'once' in value &&
    typeof value.once === 'function' &&
    'on' in value &&
    typeof value.on === 'function' &&
    'removeListener' in value &&
    typeof value.removeListener === 'function' &&
    'destroy' in value &&
    typeof value.destroy === 'function'
  )
}

const debug = debugFactory('@z-torrent/core:torrent')
const MAX_BLOCK_LENGTH = 128 * 1024
// Bound how much cached data a small queued TCP write can keep alive.
const MAX_UPLOAD_PIECE_RATIO = 32
const PIECE_TIMEOUT = 30_000
const CHOKE_TIMEOUT = 5_000

/** Max wait before requestIdleCallback runs (browser); lower keeps streaming pipeline fed under load */
const UPDATE_IDLE_CALLBACK_TIMEOUT_MS = 50

/** Cap block requests enqueued per #updateWireWrapper pass to avoid long main-thread stalls */
const MAX_REQUESTS_PER_UPDATE = 128

const RECHOKE_INTERVAL = 10_000

const DEFAULT_NO_PEERS_INTERVAL = 30_000

export class Torrent extends EventEmitter implements TorrentWire, TorrentForFile, PeerSwarm {
  declare private?: boolean
  declare feed?: TorrentFeed | undefined
  #updateSource?: string
  declare similar?: string[]
  declare collections?: string[]
  /** Verified payload copied locally via BEP 38 during startup. */
  reusedBytes = 0
  declare so?: number[]
  declare peerAddresses?: string[]
  #instanceDebugId: string
  client: ZTorrentClient
  declare announceList?: string[][]
  announce?: string[] | undefined
  httpSeeds?: string[] | undefined
  urlList?: string[] | undefined
  path: string | null
  addUID: boolean
  rootDir: FileSystemDirectoryHandle | null
  skipVerify: boolean
  private _startupBitfield: (Uint8Array | ArrayLike<number>) | undefined
  private _store: ChunkStoreConstructor
  private _preloadedStore: ChunkStore | null
  private _storeCacheSlots: number
  private _destroyStoreOnDestroy: boolean
  private _getAnnounceOpts: (() => Record<string, unknown>) | undefined
  strategy: 'rarest' | 'sequential'
  maxWebConns: number
  readonly #superSeedRequested: boolean
  #superSeed: SuperSeed | undefined
  #partialSeed = false
  #uploadSlots: UploadSlots
  #rechokeIntervalId: ReturnType<typeof setInterval> | null
  private _noPeersIntervalId: ReturnType<typeof setInterval> | null
  private _noPeersIntervalTime: number
  private _startAsDeselected: boolean
  ready: boolean
  destroyed: boolean
  paused: boolean
  done: boolean
  metadata: Uint8Array | null
  files: File[]
  pieces: (Piece | null)[]
  #selections: Selections
  #scheduler = new RequestScheduler<PeerWire>((wire, piece) => this.#request(wire, piece))
  #verifiedCursors = new WeakMap<File | SelectionItem, number>()
  #updateQueued = false
  private _critical: number[]
  wires: PeerWire[]
  #holepunch?: Holepunch
  #connector: PeerConnector
  private _peers: Map<string, Peer>
  #xsController?: AbortController
  #discoveryPlan = new TorrentDiscovery()
  #explicitTrackers: string[] = []
  received: number
  uploaded: number
  #localDownloadSpeed: (bytes?: number) => number
  #localUploadSpeed: (bytes?: number) => number

  infoHash: string = ''
  infoHashBuffer: Uint8Array = new Uint8Array(0)
  infoHashHash: string = ''
  infoHashV2Hash: string = ''
  declare v2FileLayout?: V2FileLayoutEntry[]
  declare pieceLayersByRootHex?: Record<string, Uint8Array[]>
  infoHashV2: string = ''
  infoHashV2Buffer: Uint8Array = new Uint8Array(0)
  version?: 'v1' | 'v2' | 'hybrid'
  name: string = ''
  info?: Record<string, unknown>
  length: number = 0
  pieceLength: number = 0
  lastPieceLength: number = 0
  pieces_: Uint8Array[] = []
  magnetURI: string = ''
  torrentFile: Uint8Array | null = null
  discovery: Discovery | null = null
  store: ChunkStore | null = null
  storeOpts?: Record<string, unknown> | undefined
  alwaysChokeSeeders: boolean
  bitfield: BitField | null = null
  rarityMap: RarityMap | null = null
  xs?: string | string[]
  #numConns: number = 0
  readonly playbackBps?: number
  #verified = 0
  #budget = new PeerBudget()
  #grant: number
  #started = 0
  #lastReview = 0
  #lastReceived = 0
  #nextRotation = 0
  #retiring = new Map<PeerWire, number>()
  #demand: PeerDemand
  #pendingBlocks = new Set<BlockRequest>()
  #backups = 0
  readonly #padding = new Map<number, number>()
  #v2Roots?: Uint8Array[]
  private _hashes: (string | Uint8Array)[] = []
  private _idleEmitted: boolean = false

  constructor(
    torrentId: string | ArrayBufferView | ParsedTorrent | null,
    client: ZTorrentClient,
    opts: TorrentOpts = {}
  ) {
    super()

    const platform = client.platform

    this.#instanceDebugId = 'unknown infohash'
    this.client = client
    if (opts.playbackBps !== undefined) {
      if (!Number.isFinite(opts.playbackBps) || opts.playbackBps <= 0)
        throw new RangeError('Invalid playbackBps')
      this.playbackBps = opts.playbackBps
    }
    this.#grant = client.peerPool?.limit ?? Infinity
    this.#demand = {
      slots: () => this.#numConns + this.#connector.pending,
      wanted: 0,
      playback: false,
      review: (now) => {
        this.#demand.playback = this.#hasStream()
        this.#reviewPeers(now)
        const limit = client.adaptivePeers ? this.#budget.target : client.maxConns
        this.#demand.wanted = Math.min(limit, this.paused ? this.#numConns : this._peers.size)
      },
      apply: (grant) => this.#applyGrant(grant),
    }

    this.announce = opts.announce
    this.httpSeeds = opts.httpSeeds
    this.urlList = opts.urlList

    this.path = opts.path || platform.tmpDir
    this.addUID = opts.addUID || false
    this.rootDir = opts.rootDir || null
    this.skipVerify = !!opts.skipVerify
    this._startupBitfield = opts.bitfield
    this._store = opts.store || platform.defaultStore
    this._preloadedStore = opts.preloadedStore || null
    this._storeCacheSlots = opts.storeCacheSlots !== undefined ? opts.storeCacheSlots : 20
    this._destroyStoreOnDestroy = opts.destroyStoreOnDestroy || false
    this.store = null
    this.storeOpts = opts.storeOpts
    this.alwaysChokeSeeders = opts.alwaysChokeSeeders ?? true

    this._getAnnounceOpts = opts.getAnnounceOpts

    if (typeof opts.private === 'boolean') this.private = opts.private

    this.strategy = opts.strategy || 'sequential'

    this.maxWebConns = opts.maxWebConns || 4

    this.#superSeedRequested = opts.superSeed === true
    if (this.#superSeedRequested && (opts.uploads === false || (opts.uploads ?? 1) <= 0))
      throw new Error('superSeed requires uploads')
    this.#uploadSlots = new UploadSlots(
      opts.uploads === false || opts.uploads === 0 ? 0 : +opts.uploads! || 10
    )
    this.#rechokeIntervalId = null
    this._noPeersIntervalId = null
    this._noPeersIntervalTime = opts.noPeersIntervalTime
      ? opts.noPeersIntervalTime * 1000
      : DEFAULT_NO_PEERS_INTERVAL
    this._startAsDeselected = opts.deselect || false

    this.ready = false
    this.destroyed = false
    this.paused = opts.paused || false
    this.done = false

    this.metadata = null
    this.files = []

    this.pieces = []

    this.#selections = new Selections()
    this._critical = []

    this.wires = []

    if (client.utp && client.utPex) {
      this.#holepunch = new Holepunch(this, (addr, v2) => {
        if (
          (!client.seedOutgoingConnections && this.done) ||
          this.#numConns + this.#connector.pending >= this.peerLimit ||
          (client.peerPool?.free ?? 1) <= 0
        )
          return
        this.#addPeer(addr, 'utp', Peer.SOURCE_UT_PEX, v2, 0, true)
      })
    }
    this.#connector = new PeerConnector(
      client,
      this.#addPeer.bind(this),
      this.#debug.bind(this),
      this.#registerPeer.bind(this),
      (addr, v2) => this.#holepunch?.rendezvous(addr, v2)
    )

    this._peers = new Map()

    this.received = 0
    this.uploaded = 0
    this.#localDownloadSpeed = throughput()
    this.#localUploadSpeed = throughput()

    if (torrentId !== null)
      this.applyTorrentInput(torrentId).catch((err: Error) => this.#destroyTorrent(err))

    this.#debug('new torrent')
  }

  get timeRemaining(): number {
    if (this.done) return 0
    if (this.downloadSpeed === 0) return Infinity
    return ((this.length - this.downloaded) / this.downloadSpeed) * 1000
  }

  get downloaded(): number {
    if (!this.bitfield) return 0
    if (this.version === 'v2' && this.files.length > 1)
      return this.files.reduce((sum, file) => sum + file.downloaded, 0)
    let downloaded = 0
    for (let index = 0, len = this.pieces.length; index < len; ++index) {
      if (this.bitfield.get(index)) {
        downloaded += index === len - 1 ? this.lastPieceLength : this.pieceLength
      } else {
        const piece = this.pieces[index]
        if (piece) downloaded += piece.length - piece.missing
      }
    }
    return downloaded
  }

  get downloadSpeed(): number {
    return this.#localDownloadSpeed()
  }

  get uploadSpeed(): number {
    return this.#localUploadSpeed()
  }

  get progress(): number {
    return this.length ? this.downloaded / this.length : 0
  }

  get ratio(): number {
    return this.uploaded / (this.received || this.length)
  }

  /** Whether BEP 16 initial seeding is active for this torrent. */
  get superSeed(): boolean {
    return !!this.#superSeed
  }

  /** Whether every piece is verified, including files outside the current selection. */
  get isSeeder(): boolean {
    return this.pieces.length > 0 && this.#verified === this.pieces.length
  }

  /** Whether this torrent can advertise a complete upload source. */
  get canSeed(): boolean {
    return this.isSeeder && this.#uploadSlots.enabled && this.client.throttleGroups.up.rate !== 0
  }

  /** BEP 21 — all selected pieces are verified, but the torrent is incomplete. */
  get partialSeed(): boolean {
    return this.#partialSeed
  }

  get numPeers(): number {
    return this.wires.length
  }

  get torrentFileBlob(): Blob | null {
    if (!this.torrentFile) return null
    return new Blob([this.torrentFile as BlobPart], { type: 'application/x-bittorrent' })
  }

  #getQueuedPeerCount(): number {
    return this._peers.size - this.#numConns
  }

  async applyTorrentInput(torrentId: string | ArrayBufferView | ParsedTorrent): Promise<void> {
    if (this.destroyed) return

    if (typeof torrentId === 'string' && parseUpdateSource(torrentId)) {
      if (!this.client.resolveUpdate) throw new Error('BEP 46 requires a DHT client')
      this.#updateSource = torrentId
      torrentId = (await this.client.resolveUpdate(torrentId)).magnet
      if (this.destroyed) return
    }
    const input = ArrayBuffer.isView(torrentId)
      ? new Uint8Array(torrentId.buffer, torrentId.byteOffset, torrentId.byteLength)
      : torrentId
    let parsedTorrent: ParsedTorrent | null = null
    try {
      parsedTorrent = await parseTorrent(input)
    } catch {
      // Fall through to remote resolution for URLs and paths.
    }
    if (parsedTorrent) {
      queueMicrotask(() => {
        if (this.destroyed) return
        this.#onParsedTorrent(parsedTorrent!)
      })
    } else {
      if (typeof input !== 'string' && !(input instanceof Uint8Array)) {
        return this.#destroyTorrent(new Error('Invalid torrent identifier'))
      }
      remote(
        input,
        { headers: { 'user-agent': 'Z-Torrent/0.1 (https://github.com/skrylnikov/z-torrent)' } },
        ((err: Error | null, parsedTorrent?: ParsedTorrent) => {
          if (this.destroyed) return
          if (err) return this.#destroyTorrent(err)
          if (parsedTorrent) this.#onParsedTorrent(parsedTorrent)
        }) as (err: Error | null, parsed?: unknown) => void
      )
    }
  }

  #onParsedTorrent(parsedTorrent: ParsedTorrent): void {
    if (this.destroyed) return

    this.#explicitTrackers = [...(parsedTorrent.announce ?? []), ...(this.announce ?? [])]
    this.#processParsedTorrent(parsedTorrent)

    if (!this.infoHash) {
      return this.#destroyTorrent(new Error('Malformed torrent data: No info hash'))
    }

    this.#rechokeIntervalId = setInterval(() => {
      if (this.ready) this.#uploadSlots.update(this.wires)
    }, RECHOKE_INTERVAL)
    this.#rechokeIntervalId?.unref?.()

    this.emit('_infoHash', this.infoHash)
    if (this.destroyed) return

    this.emit('infoHash', this.infoHash)
    if (this.destroyed) return

    if (this.client.listening) {
      this.#onListening()
    } else {
      this.client.once('listening', () => {
        this.#onListening()
      })
    }
  }

  /**
   * BEP 52: without a v1 info-hash, the value in the peer handshake is the first 20 bytes
   * of SHA-256(bencoded info). Hybrid torrents keep the v1 SHA-1 info-hash from the file.
   */
  #applyV2PeerProtocolInfoHash(): void {
    if (this.infoHash) return
    const v2b = this.infoHashV2Buffer
    if (!v2b || v2b.length !== 32) return
    const slice = v2b.slice(0, 20)
    this.infoHashBuffer = slice
    this.infoHash = arr2hex(slice)
  }

  #processParsedTorrent(parsedTorrent: ParsedTorrent): void {
    parsedTorrent.announce = parsedTorrent.announce || []
    parsedTorrent.urlList = parsedTorrent.urlList || []

    if (typeof this.private !== 'undefined') {
      parsedTorrent.private = this.private
    }

    if (parsedTorrent.private) {
      parsedTorrent.announce = this.#explicitTrackers
    } else if (Array.isArray(this.announce)) {
      parsedTorrent.announce = parsedTorrent.announce.concat(this.announce)
    }

    const globalTracker = this.client.tracker
    if (globalTracker && typeof globalTracker === 'object' && !parsedTorrent.private) {
      const extra = globalTracker.announce
      if (extra != null) {
        const extraList = typeof extra === 'string' ? [extra] : extra
        parsedTorrent.announce = parsedTorrent.announce.concat(extraList)
      }
    }

    const { WEBTORRENT_ANNOUNCE } = globalThis as typeof globalThis & {
      WEBTORRENT_ANNOUNCE?: string | string[]
    }
    if (this.client.tracker && WEBTORRENT_ANNOUNCE && !parsedTorrent.private) {
      parsedTorrent.announce = parsedTorrent.announce.concat(WEBTORRENT_ANNOUNCE)
    }

    if (parsedTorrent.httpSeeds || this.httpSeeds) {
      parsedTorrent.httpSeeds = [
        ...new Set([...(parsedTorrent.httpSeeds ?? []), ...(this.httpSeeds ?? [])]),
      ]
    }
    if (this.urlList) {
      parsedTorrent.urlList = parsedTorrent.urlList.concat(this.urlList)
    }

    parsedTorrent.announce = Array.from(new Set(parsedTorrent.announce)) as string[]
    parsedTorrent.urlList = Array.from(new Set(parsedTorrent.urlList)) as string[]

    if (parsedTorrent.infoHash && parsedTorrent.infoHash !== this.infoHash) this.infoHashHash = ''
    const { pieces, ...fields } = parsedTorrent
    if (pieces) this._hashes = pieces
    Object.assign(this, fields)
    if (this.#updateSource && this.feed && !this.feed.archive)
      this.feed = { ...this.feed, source: this.#updateSource }

    this.#applyV2PeerProtocolInfoHash()

    if (this.infoHashBuffer.length > 0) {
      this.#instanceDebugId = arr2hex(this.infoHashBuffer).substring(0, 7)
    } else if (this.infoHash.length >= 7) {
      this.#instanceDebugId = this.infoHash.substring(0, 7)
    }

    const magnetOpts = { ...parsedTorrent }
    if (this.version === 'v2' || this.infoHash === this.infoHashV2?.slice(0, 40)) {
      delete magnetOpts.infoHash
      delete magnetOpts.infoHashBuffer
    }
    if (magnetOpts.xs === undefined) delete magnetOpts.xs
    this.magnetURI = toMagnetURI(magnetOpts)
    this.torrentFile = toTorrentFile(parsedTorrent)
  }

  #onListening(): void {
    if (this.destroyed) return
    this.#connector.priority.bind(this.client.address?.()?.address, this.client.torrentPort)

    if (!this.private && this.client.platform.connectPeer && this.peerAddresses) {
      for (const address of this.peerAddresses) {
        if (this.destroyed) return
        this.addPeer(address)
      }
    }

    if (this.info) {
      this.#onMetadata()
    } else {
      if (this.xs) this.#getMetadataFromServer()
      this.#startDiscovery()
    }
  }

  #retireDiscovery(dropPeers = true): void {
    const old = this.discovery
    this.discovery = null
    if (this._noPeersIntervalId) clearInterval(this._noPeersIntervalId)
    old?.destroy()
    if (!dropPeers) return
    this.#connector.reset()
    for (const peer of this._peers.values()) peer.destroy()
  }

  #startDiscovery(): void {
    if (this.discovery || this.destroyed) return

    const discovery = this.#discoveryPlan.start(this, this._getAnnounceOpts)
    this.discovery = discovery
    const switchTracker = (): boolean => {
      if (this.destroyed || this.discovery !== discovery || !this.#discoveryPlan.advance())
        return false
      this.#retireDiscovery(!!this.private)
      this.#startDiscovery()
      return true
    }
    discovery.on('trackerError', switchTracker)
    discovery.on('error', (...args: unknown[]) => {
      if (this.discovery === discovery && !switchTracker()) this.#destroyTorrent(args[0] as Error)
    })

    discovery.on('demand', (peer: unknown) => {
      if (
        this.discovery !== discovery ||
        this.destroyed ||
        this.private ||
        !this.canSeed ||
        typeof peer !== 'string'
      )
        return
      this.emit('peerDemand', peer)
      if (
        !this.destroyed &&
        !this.paused &&
        this.client.seedOutgoingConnections !== false &&
        this.#numConns + this.#connector.pending < this.peerLimit &&
        (this.client.peerPool?.free ?? 1) > 0
      )
        this.addPeer(peer, Peer.SOURCE_TRACKER)
    })

    this.discovery.on('peer', (...args: unknown[]) => {
      const peer = args[0]
      const source = args[1]
      if (typeof peer !== 'string' && !isWebPeer(peer)) {
        this.emit('warning', new Error('Invalid peer from discovery'))
        return
      }
      if (source !== 'tracker' && source !== 'dht' && source !== 'lsd') {
        if (typeof peer !== 'string') peer.destroy()
        this.emit('warning', new Error('Unknown discovery source'))
        return
      }
      if (this.discovery !== discovery || (this.private && source !== Peer.SOURCE_TRACKER)) {
        if (typeof peer !== 'string') peer.destroy()
        return
      }
      this.#debug('peer %s discovered via %s', peer, source)
      if (typeof peer === 'string') {
        if (!this.destroyed) this.addPeer(peer, source, args[2] === true)
      } else {
        this.#addWebPeer(peer, source, args[2] === true)
      }
    })

    const sources = new Set<string>()
    if (!this.private && !this.client.platform.isBrowser && this.client.lsd)
      sources.add(Peer.SOURCE_LSD)
    if (this.client.utPex && !this.private) sources.add(Peer.SOURCE_UT_PEX)
    const reportNoPeers = (source: string): void => {
      if (this.destroyed) return
      for (const peer of this._peers.values()) {
        if (peer.source === source) return
      }
      this.emit('noPeers', source)
    }
    this._noPeersIntervalId = setInterval(() => {
      for (const source of sources) reportNoPeers(source)
    }, this._noPeersIntervalTime)
    this._noPeersIntervalId.unref?.()

    this.discovery.on('trackerAnnounce', (externalIp: unknown) => {
      if (this.discovery !== discovery) return
      this.#connector.priority.observe(externalIp)
      this.#discoveryPlan.announced()
      this.emit('trackerAnnounce')
      sources.add(Peer.SOURCE_TRACKER)
      // Trackers emit the update before the peers in the same response.
      queueMicrotask(() => reportNoPeers(Peer.SOURCE_TRACKER))
    })

    this.discovery.on('dhtAnnounce', () => {
      this.emit('dhtAnnounce')
      sources.add(Peer.SOURCE_DHT)
      reportNoPeers(Peer.SOURCE_DHT)
    })

    this.discovery.on('warning', (...args: unknown[]) => {
      this.emit('warning', args[0] as Error)
    })
  }

  #matchesMetadata(parsed: { infoHash?: string; infoHashV2?: string }): boolean {
    if (this.infoHashV2 && parsed.infoHashV2 !== this.infoHashV2) return false
    return this.infoHash === this.infoHashV2?.slice(0, 40) || parsed.infoHash === this.infoHash
  }

  #getMetadataFromServer(): void {
    const xsList = Array.isArray(this.xs) ? this.xs : [this.xs]
    const urls = xsList.filter((u): u is string => typeof u === 'string')
    const controller = new AbortController()
    this.#xsController = controller
    for (const url of urls) {
      this.#getMetadataFromURL(url, controller.signal).catch((err: unknown) => {
        if (controller.signal.aborted) return
        const message = err instanceof Error ? err.message : String(err)
        this.emit('warning', new Error(`http error from xs param: ${message}`))
      })
    }
  }

  async #getMetadataFromURL(url: string, signal: AbortSignal): Promise<void> {
    if (url.indexOf('http://') !== 0 && url.indexOf('https://') !== 0) {
      this.emit('warning', new Error(`skipping non-http xs param: ${url}`))
      return
    }

    const res = await fetch(url, {
      method: 'GET',
      headers: { 'user-agent': 'Z-Torrent/0.1 (https://github.com/skrylnikov/z-torrent)' },
      signal,
    })

    if (this.destroyed) return
    if (this.metadata) return

    if (res.status !== 200) {
      this.emit('warning', new Error(`non-200 status code ${res.status} from xs param: ${url}`))
      return
    }

    const torrentBuf = new Uint8Array(await res.arrayBuffer())
    const parsedTorrent = await parseTorrent(torrentBuf)

    if (signal.aborted || this.metadata) return
    if (!parsedTorrent) {
      this.emit('warning', new Error(`got invalid torrent file from xs param: ${url}`))
      return
    }

    if (!this.#matchesMetadata(parsedTorrent)) {
      this.emit(
        'warning',
        new Error(`got torrent file with incorrect info hash from xs param: ${url}`)
      )
      return
    }

    this.#onMetadata(parsedTorrent)
  }

  #registerPeer(newPeer: Peer): void {
    if (!this.#started) {
      this.#started = this.#lastReview = performance.now()
      this.#nextRotation = this.#started + 3000
      this.client.peerPool?.add(this.#demand)
    }
    newPeer.on('download', (downloaded: number) => {
      if (this.destroyed) return
      this.received += downloaded
      this.#localDownloadSpeed(downloaded)
      this.client.recordDownload(downloaded)
      this.emit('download', downloaded)
      if (this.destroyed) return
      this.client.emit('download', downloaded)
    })

    newPeer.on('upload', (uploaded: number) => {
      if (this.destroyed) return
      this.uploaded += uploaded
      this.#localUploadSpeed(uploaded)
      this.client.recordUpload(uploaded)
      this.emit('upload', uploaded)
      if (this.destroyed) return
      this.client.emit('upload', uploaded)
    })

    if (newPeer.connected) {
      this.#numConns += 1
    } else {
      newPeer.once('connect', () => {
        if (this.destroyed) return
        this.#numConns += 1
      })
    }
    newPeer.once('disconnect', () => {
      this.#numConns -= 1
    })

    this._peers.set(newPeer.id, newPeer)
  }

  acceptIncomingPeer(peer: Peer): void {
    if (this.destroyed) return peer.destroy(new Error('torrent is destroyed'))
    if (this.paused) return peer.destroy(new Error('torrent is paused'))

    const existing = this._peers.get(peer.id)
    if (existing && peer.type === Peer.TYPE_UTP_INCOMING) {
      if (existing.connected) return peer.destroy(undefined, true)
      // Let both µTP handshakes finish before closing the duplicate.
      if (existing.holepunch) existing.simultaneous = peer
      else this.removePeer(existing)
    }

    this.#debug('add incoming peer %s', peer.id)

    this.#registerPeer(peer)
  }

  #addPeer(
    addr: string,
    type: string,
    source: PeerSource,
    useV2 = false,
    retries = 0,
    holepunch = false
  ): Peer | null {
    if (this.destroyed) return null
    if (typeof addr === 'string' && !this.#validAddr(addr)) {
      this.#debug('ignoring peer: invalid %s', addr)
      return null
    }

    const id = addr
    if (this._peers.has(id)) {
      this.#debug('ignoring peer: duplicate (%s)', id)
      return null
    }

    if (this.paused) {
      this.#debug('ignoring peer: torrent is paused')
      return null
    }

    this.#debug('add peer %s', id)

    const newPeer =
      type === 'utp'
        ? Peer.createUTPOutgoingPeer(addr, this, this.client.throttleGroups, source)
        : Peer.createTCPOutgoingPeer(addr, this, this.client.throttleGroups, source)

    newPeer.useV2 = useV2
    newPeer.holepunch = holepunch
    newPeer.retries = retries
    this.#registerPeer(newPeer)

    this.#connector.enqueue(newPeer)
    this.#drain()

    return newPeer
  }

  #addWebPeer(peer: WebPeerConnection, source: PeerSource, useV2: boolean): void {
    if (this.destroyed) {
      peer.destroy()
      return
    }

    const id = peer.id
    if (this._peers.has(id)) {
      this.#debug('ignoring peer: duplicate (%s)', id)
      peer.destroy()
      return
    }

    if (this.paused) {
      this.#debug('ignoring peer: torrent is paused')
      peer.destroy()
      return
    }

    this.#debug('add peer %s', id)

    const newPeer = Peer.createWebRTCPeer(peer, this, this.client.throttleGroups, source, {
      useV2,
    })

    this.#registerPeer(newPeer)
  }

  #makeRoom(wire: PeerWire): boolean {
    if (wire.type !== 'tcpIncoming' && wire.type !== 'utpIncoming') return false
    if (this.wires.length !== this.peerLimit || this.#retiring.size || !this.metadata) return false
    // The incoming connection already occupies one session slot.
    if ((this.client.peerPool?.excess ?? 0) > 1) return false
    if (wire.remoteAddress && this.client.blocked?.contains(wire.remoteAddress)) return false
    const priority = this.#connector.priority
    let lowest = priority.rank(wire.remoteAddress, wire.remotePort)
    if (lowest === undefined) return false
    let victim: Peer | undefined
    for (const peer of this._peers.values()) {
      const other = peer.wire
      if (
        !peer.connected ||
        !other ||
        other === wire ||
        other.v2Swarm !== wire.v2Swarm ||
        other.type === 'webSeed' ||
        other.type === 'webrtc' ||
        other.requests.length ||
        other.peerRequests.length ||
        other.downloadSpeed() ||
        other.uploadSpeed()
      )
        continue
      const rank = priority.rank(other.remoteAddress, other.remotePort)
      if (rank !== undefined && rank < lowest) {
        victim = peer
        lowest = rank
      }
    }
    if (!victim) return false
    victim.destroy()
    return true
  }

  handleWire(wire: PeerWire, addr?: string): void {
    this.#debug('got wire %s (%s)', wire._debugId, addr || 'Unknown')

    if (addr) {
      const parts = addrToIPPort(addr)
      wire.remoteAddress = parts[0]
      wire.remotePort = parts[1]
    }

    if (
      (this.wires.length >= this.peerLimit && !this.#makeRoom(wire)) ||
      this.client.peerPool?.overCapacity
    ) {
      wire.destroy()
      return
    }
    this.wires.push(wire)
    wire.once('close', () => {
      this.#retiring.delete(wire)
    })

    const dht = this.client.dht
    if (!this.private && dht?.listening) {
      wire.on('port', (port: number) => {
        if (this.destroyed || dht.destroyed) return
        if (!wire.remoteAddress) return this.#debug('ignoring PORT from peer with no address')
        if (dht.supports?.(wire.remoteAddress) === false) return
        if (port === 0 || port > 65535) return this.#debug('ignoring invalid PORT from peer')
        this.#debug('port: %s (from %s)', port, addr)
        dht.addNode?.({ host: wire.remoteAddress, port })
      })
    }

    wire.on('timeout', () => {
      this.#debug('wire timeout (%s)', addr)
      wire.destroy()
    })

    if (wire.type !== 'webSeed') {
      wire.setTimeout(PIECE_TIMEOUT, true)
    }

    wire.setKeepAlive(true)
    let pendingHashRequests = 0
    wire.on('hash_request', async (request: HashWirePayload) => {
      if (!wire.v2Swarm && !(wire.extensions.v2 && wire.peerExtensions.v2)) return
      const { piecesRoot, baseLayer, index, length, proofLayers } = request
      const args = [piecesRoot, baseLayer, index, length, proofLayers] as const
      if (pendingHashRequests >= 4) return wire.hashReject(...args)
      pendingHashRequests++
      const data = await hashResponse(this, request).catch(() => null)
      pendingHashRequests--
      if (wire.destroyed) return
      if (data) wire.hashes(...args, data)
      else wire.hashReject(...args)
    })

    // Local metadata is already verified. Install it synchronously so the first
    // extended handshake includes metadata_size, even with asynchronous Web Crypto.
    wire.use(
      createUtMetadata(
        this.metadata ?? undefined,
        !this.metadata && this.infoHashV2 ? { infoHashV2: this.infoHashV2 } : {}
      )
    )
    wire.ut_metadata!.on('warning', (err: Error) => {
      this.#debug('ut_metadata warning: %s', err.message)
    })

    if (!this.metadata) {
      wire.ut_metadata!.on('metadata', async (metadata: Uint8Array) => {
        this.#debug('got metadata via ut_metadata')
        try {
          const parsed = parseTorrentMetadata(metadata)
          if (!this.#matchesMetadata(parsed)) throw new Error('Unexpected metadata info hash')
          if (parsed.v2FileLayout) {
            if (parsed.version === 'hybrid' && !this.infoHashV2 && !wire.v2Swarm) {
              // A legacy btih peer may only provide BEP 9. Stay in the v1 swarm.
              parsed.version = 'v1'
              delete parsed.infoHashV2
              delete parsed.infoHashV2Buffer
            } else {
              parsed['piece layers'] = await fetchPieceLayers(wire, parsed)
              this.#onMetadata((await parseTorrent(toTorrentFile(parsed))) as ParsedTorrent)
              return
            }
          }
          this.#onMetadata(parsed as ParsedTorrent)
        } catch (err) {
          if (this.destroyed || this.metadata) return
          this.emit('warning', err)
          wire.destroy()
        }
      })
      wire.ut_metadata!.fetch()
    }

    if (this.client.utPex && !this.private) {
      wire.use(UtPex)
      if (
        wire.remoteAddress &&
        this.#isIPv4(wire.remoteAddress.replace(/^::ffff:/i, '')) &&
        (wire.type?.startsWith('tcp') || wire.type?.startsWith('utp'))
      ) {
        this.#holepunch?.attach(wire)
      }
      wire.ut_pex!.on('peer', (peer: string) => {
        if (this.private) return
        if (!this.client.seedOutgoingConnections && this.done) {
          this.#debug(
            'ut_pex ignoring peer %s: torrent is done and seedOutgoingConnections is false',
            peer
          )
          return
        }
        this.#debug('ut_pex: got peer: %s (from %s)', peer, addr)
        this.addPeer(peer, Peer.SOURCE_UT_PEX, wire.v2Swarm)
      })
      wire.ut_pex!.on('dropped', (peer: string) => {
        if (this.private) return
        const peerObj = this._peers.get(peer)
        if (peerObj && !peerObj.connected) {
          this.#debug('ut_pex: dropped peer: %s (from %s)', peer, addr)
          this.removePeer(peer)
        }
      })
      wire.once('close', () => {
        wire.ut_pex!.reset()
      })
    }

    wire.use(LtDontHave)
    if (this.partialSeed) wire.extendedHandshake['upload_only'] = 1

    this.emit('wire', wire, addr)

    if (this.ready) {
      queueMicrotask(() => {
        this.#onWireWithMetadata(wire)
      })
    }
  }

  #onWireWithMetadata(wire: PeerWire): void {
    let timeoutId: ReturnType<typeof setTimeout> | null = null

    const onChokeTimeout = () => {
      if (this.destroyed || wire.destroyed) return
      if (this.#getQueuedPeerCount() > 2 * (this.#numConns - this.numPeers) && wire.amInterested) {
        wire.destroy()
      } else {
        timeoutId = setTimeout(onChokeTimeout, CHOKE_TIMEOUT)
        timeoutId?.unref?.()
      }
    }

    const updateSeedStatus = () => {
      const peerPieces = wire.peerPieces
      if (!peerPieces) return
      let allPieces = true
      for (let i = 0; i < this.pieces.length; ++i) {
        if (!peerPieces.get(i)) {
          allPieces = false
          break
        }
      }
      if (allPieces) {
        wire.isSeeder = true
        if (this.alwaysChokeSeeders) wire.choke()
      } else {
        wire.isSeeder = false
      }
    }

    wire.on('bitfield', () => {
      updateSeedStatus()
      this.#update()
      this.#updateWireInterest(wire)
    })

    wire.on('have', () => {
      updateSeedStatus()
      this.#update()
      this.#updateWireInterest(wire)
    })
    wire.lt_donthave?.on('donthave', (index) => {
      this.rarityMap?.withdraw(index)
      const wasSeeder = wire.isSeeder
      updateSeedStatus()
      if (wasSeeder && wire.amChoking) this.#uploadSlots.update(this.wires)
      this.#update()
      this.#updateWireInterest(wire)
    })

    wire.on('have-all', () => {
      this.rarityMap?.recalculate()
      wire.isSeeder = true
      if (this.alwaysChokeSeeders) wire.choke()
      this.#update()
      this.#updateWireInterest(wire)
    })

    wire.on('have-none', () => {
      wire.isSeeder = false
      this.#update()
      this.#updateWireInterest(wire)
    })

    wire.on('allowed-fast', () => {
      this.#update()
    })

    wire.once('interested', () => {
      wire.unchoke()
    })

    wire.once('close', () => {
      if (timeoutId) clearTimeout(timeoutId)
    })

    wire.on('choke', () => {
      if (wire.type === 'webSeed') return
      if (timeoutId) clearTimeout(timeoutId)
      timeoutId = setTimeout(onChokeTimeout, CHOKE_TIMEOUT)
      timeoutId?.unref?.()
    })

    wire.on('unchoke', () => {
      if (timeoutId) clearTimeout(timeoutId)
      this.#update()
    })

    const useCachedPiece =
      (wire.type === 'tcpIncoming' || wire.type === 'tcpOutgoing') &&
      !this.client.platform.isBrowser &&
      this._store === this.client.platform.defaultStore &&
      !this._preloadedStore &&
      this._storeCacheSlots > 0

    wire.on('request', (index, offset, length, cb) => {
      if (length > MAX_BLOCK_LENGTH) return wire.destroy()
      const size = index === this.pieces.length - 1 ? this.lastPieceLength : this.pieceLength
      const end = offset + length
      if (
        index < 0 ||
        index >= this.pieces.length ||
        this.pieces[index] ||
        offset < 0 ||
        length <= 0 ||
        offset >= size ||
        (end > size &&
          (this.version !== 'v2' ||
            length > Piece.BLOCK_LENGTH ||
            end > Math.ceil(size / Piece.BLOCK_LENGTH) * Piece.BLOCK_LENGTH)) ||
        (this.#superSeed && !this.#superSeed.request(wire, index))
      ) {
        return cb(new Error('Requested block unavailable'), null)
      }
      if (end > size) {
        // libtorrent can request the complete final block of a v2-only torrent.
        const available = size - offset
        return this.store!.get(index, { offset, length: available }, (err, chunk) => {
          if (err || chunk?.length !== available)
            return cb(err ?? new Error('Incomplete chunk read'), null)
          const block = new Uint8Array(length)
          block.set(chunk)
          cb(null, block)
        })
      }
      if (
        useCachedPiece &&
        length < this.pieceLength &&
        length * MAX_UPLOAD_PIECE_RATIO >= this.pieceLength
      ) {
        // The cache already reads whole pieces. A range request would copy each block.
        return this.store!.get(index, {}, (err: Error | null, piece?: Uint8Array) => {
          if (err) return cb(err, null)
          if (!piece || piece.length < offset + length) {
            return cb(new Error('Requested block unavailable'), null)
          }
          cb(null, piece.subarray(offset, offset + length))
        })
      }
      this.store!.get(index, { offset, length }, (err, chunk) => cb(err, chunk ?? null))
    })

    if (this.#superSeed && wire.type !== 'webSeed') this.#superSeed.attach(wire)
    else if (wire.hasFast && this.#hasAllPieces()) wire.haveAll()
    else if (wire.hasFast && this.#hasNoPieces()) wire.haveNone()
    else wire.bitfield(this.bitfield!)

    this.#updateWireInterest(wire)

    const dht = this.client.dht
    if (!this.private && wire.peerExtensions?.dht && dht?.listening) {
      const address = dht.address()
      if (address && (!wire.remoteAddress || dht.supports?.(wire.remoteAddress) !== false))
        wire.port(address.port)
    }

    if (wire.type !== 'webSeed' && wire.peerChoking) {
      timeoutId = setTimeout(onChokeTimeout, CHOKE_TIMEOUT)
      timeoutId?.unref?.()
    }

    wire.isSeeder = false
    updateSeedStatus()
    // The handshake, bitfield and unchoke can share one socket read.
    if (!wire.peerChoking || wire.peerAllowedFastSet.length) this.#deferUpdate()
  }

  #updateWireInterest(wire: PeerWire): void {
    if (this.done || this.partialSeed) {
      wire.uninterested()
      return
    }
    let interested = false
    for (let index = 0; index < this.pieces.length; ++index) {
      if (this.pieces[index] && wire.peerPieces?.get(index)) {
        interested = true
        break
      }
    }
    if (interested) wire.interested()
    else wire.uninterested()
  }

  // One socket read can complete several requests before the scheduler runs.
  #deferUpdate(): void {
    if (this.#updateQueued) return
    this.#updateQueued = true
    queueMicrotask(() => {
      this.#updateQueued = false
      this.#update()
    })
  }

  #update(): void {
    const idleCallback = this.client.platform.idleCallback
    if (idleCallback) {
      idleCallback(() => this.#updateWireWrapper(), { timeout: UPDATE_IDLE_CALLBACK_TIMEOUT_MS })
    } else {
      this.#updateWireWrapper()
    }
  }

  #updateWireWrapper(): void {
    if (!this.ready || this.destroyed || this.done || !this.bitfield) return
    const playbackBps = this.playbackBps && this.#hasStream() ? this.playbackBps : 0
    let enqueued = 0
    let anyProgress = true
    while (anyProgress && enqueued < MAX_REQUESTS_PER_UPDATE) {
      anyProgress = false
      for (const wire of randomOrder(this.wires)) {
        if (
          !this.#retiring.has(wire) &&
          this.#scheduler.schedule(wire, this.#selections, this, playbackBps)
        ) {
          anyProgress = true
          enqueued++
        }
      }
    }
    if (anyProgress) {
      queueMicrotask(() => this.#updateWireWrapper())
    }
    this.#checkIdle()
  }

  #request(wire: PeerWire, index: number): boolean {
    if (this.bitfield!.get(index)) return false
    const piece = this.pieces[index]
    if (!piece) return false
    const isWebSeed = wire.type === 'webSeed'
    const reservation = isWebSeed ? piece.reserveRemaining() : piece.reserve()
    if (reservation === -1) return false

    const request = {
      index,
      piece,
      reservation,
      started: performance.now(),
      owner: wire,
      backup: undefined,
    }
    this.#pendingBlocks.add(request)
    this.#sendBlock(wire, request)
    return true
  }

  #rescueBlocks(now: number, remaining: number): void {
    if (this.#backups >= 8 || this.wires.length < 2) return
    const idle = this.wires.filter(
      (w) =>
        !w.destroyed &&
        !w.peerChoking &&
        !w.requests.length &&
        w.type !== 'webSeed' &&
        !this.#retiring.has(w)
    )
    if (!idle.length) return
    idle.sort((a, b) => b.downloadSpeed() - a.downloadSpeed())
    for (const request of this.#pendingBlocks) {
      const { index, owner, started } = request
      if (
        request.backup ||
        owner.type === 'webSeed' ||
        now - started < 350 ||
        (remaining > 8 && !this._critical[index])
      )
        continue
      const other = idle.findIndex((w) => w !== owner && w.peerPieces.get(index))
      if (other < 0) continue
      request.backup = idle.splice(other, 1)[0]!
      this.#backups++
      this.#sendBlock(request.backup, request)
      if (!idle.length || this.#backups >= 8) break
    }
  }

  #sendBlock(wire: PeerWire, request: BlockRequest): void {
    const { index, piece, reservation } = request
    const isWebSeed = wire.type === 'webSeed'
    const chunkOffset = piece.chunkOffset(reservation)
    const chunkLength = isWebSeed
      ? piece.chunkLengthRemaining(reservation)
      : piece.chunkLength(reservation)

    wire.request(index, chunkOffset, chunkLength, (err, chunk) => {
      if (this.destroyed || !this.#pendingBlocks.has(request)) return
      if (request.backup) {
        this.#backups--
        const other = request.owner === wire ? request.backup : request.owner
        request.backup = undefined
        if (err || !chunk) {
          request.owner = other
          return this.#deferUpdate()
        }
        // cancel() synchronously calls the losing request's callback.
        this.#pendingBlocks.delete(request)
        other.cancel(index, chunkOffset, chunkLength)
      } else this.#pendingBlocks.delete(request)
      if (piece !== this.pieces[index]) return this.#deferUpdate()

      if (err || !chunk) {
        if (isWebSeed) piece.cancelRemaining(reservation)
        else piece.cancel(reservation)
        this.#scheduler.reset()
        return this.#deferUpdate()
      }

      if (!piece.set(reservation, chunk, wire)) return this.#deferUpdate()
      const buf = piece.flush()
      if (!buf) return this.#deferUpdate()
      void this.#storeReceivedPiece(index, buf).catch((err: Error) => this.#destroyTorrent(err))
    })
  }

  async #storeReceivedPiece(index: number, buf: Uint8Array): Promise<void> {
    const ok = await verifyPiece(this, this._hashes, this.#v2Roots, index, buf)
    if (this.destroyed) return
    if (!ok) {
      this.#markUnverified(index)
      this.#scheduler.reset()
      this.emit('warning', new Error(`Piece ${index} failed verification`))
      return this.#deferUpdate()
    }

    this.store!.put(index, buf, (err) => {
      if (this.destroyed) return
      if (err) return this.#destroyTorrent(err)
      this.#markVerified(index)
      this.wires.forEach((wire) => wire.have(index))
      this.#checkDone()
      this.#deferUpdate()
    })
  }

  #hasNoPieces(): boolean {
    for (let index = 0; index < this.pieces.length; index++) {
      if (this.bitfield!.get(index)) return false
    }
    return true
  }

  #onMetadata(metadata?: ParsedTorrent): void {
    if (this.metadata || this.destroyed) return
    this.#debug('got metadata')

    if (metadata && (metadata.infoHash || metadata.infoHashV2)) {
      if (metadata.private && this.private === undefined && this.discovery) this.#retireDiscovery()
      if (metadata.version === 'hybrid' && this.discovery) this.#retireDiscovery(false)
      this.#processParsedTorrent(metadata)
    }

    if (this.version === 'v2' || this.version === 'hybrid') {
      const layout = this.v2FileLayout
      const plm = this.pieceLayersByRootHex
      if (!layout?.length || !plm) {
        return this.#destroyTorrent(
          new Error('Invalid BitTorrent v2 torrent: missing v2 file layout or piece layers')
        )
      }
      try {
        const roots = buildV2ExpectedPieceRoots(layout, this.pieceLength, plm)
        this.#v2Roots = roots
        if (this.version === 'v2') this._hashes = roots
      } catch (err) {
        return this.#destroyTorrent(err as Error)
      }
    }

    this.metadata = this.torrentFile

    if (this.client.enableWebSeeds) {
      for (const url of this.urlList ?? []) this.addWebSeed(url)
      let count = 0
      for (const endpoint of this.httpSeeds ?? []) {
        if (typeof endpoint !== 'string' || endpoint.length > 4096) continue
        const url = URL.parse(endpoint)
        if (
          !url ||
          !['https:', 'http:'].includes(url.protocol) ||
          url.username ||
          url.password ||
          ['info_hash', 'piece', 'ranges'].some((key) => url.searchParams.has(key))
        )
          continue
        url.hash = ''
        if (this._peers.has('bep17:' + url.href)) continue
        this.addWebSeed(new WebConn(url.href, this, this.infoHash))
        if (++count === 16) break
      }
    }

    const indexedFiles = (this.files || []).map((file) => {
      if (!file.attr?.includes('p')) return new File(this, file)
      const offset = file.offset % this.pieceLength
      if (
        offset &&
        offset + file.length <= this.pieceLength &&
        (offset + file.length === this.pieceLength || file.offset + file.length === this.length)
      )
        this.#padding.set(Math.floor(file.offset / this.pieceLength), file.length)
      return null
    })
    this.files = indexedFiles.filter((file) => file !== null)
    this.pieces = this._hashes.map((_, index) => this.#newPiece(index))
    this.rarityMap = new RarityMap(this)

    let rawStore = this._preloadedStore
    if (!rawStore) {
      try {
        rawStore = new this._store(this.pieceLength, {
          ...this.storeOpts,
          torrent: this,
          path: this.path,
          files: this.files,
          length:
            this.version === 'v2' && this.pieces.length > 0
              ? (this.pieces.length - 1) * this.pieceLength + this.lastPieceLength
              : this.length,
          name: this.name + ' - ' + this.infoHash.slice(0, 8),
          addUID: this.addUID,
          rootDir: this.rootDir,
          max: this._storeCacheSlots,
        })
      } catch (error) {
        return this.#destroyTorrent(error instanceof Error ? error : new Error(String(error)))
      }
    }

    this.store =
      rawStore instanceof MemoryChunkStore
        ? rawStore
        : new BufferedStore(rawStore, this._storeCacheSlots)

    const hasStartupBitfield =
      this._startupBitfield &&
      this._startupBitfield.length === Math.ceil(this.pieces.length / 8) &&
      !this.skipVerify

    this.bitfield = new BitField(
      hasStartupBitfield
        ? new Uint8Array(this._startupBitfield as ArrayLike<number>)
        : this.pieces.length
    )
    if (hasStartupBitfield)
      this.#verified = this.pieces.reduce((n, _, i) => n + Number(this.bitfield!.get(i)), 0)
    if (this.pieces.length !== 0 && !this._startAsDeselected) {
      if (this.so?.length) {
        for (const index of this.so) indexedFiles[index]?.select()
      } else {
        this.select(0, this.pieces.length - 1)
      }
    }

    this.emit('metadata')

    if (this.destroyed) return

    void this.#prepareStore(rawStore).catch((err: unknown) =>
      this.#destroyTorrent(err instanceof Error ? err : new Error(String(err)))
    )
  }

  async #prepareStore(store: ChunkStore): Promise<void> {
    if (store.prepareEmptyFiles) await store.prepareEmptyFiles()
    if (this.destroyed) return
    if (this.skipVerify) this.#markAllVerified()
    else {
      if (this._startupBitfield || (await store.hasStoredChunks?.()) !== false) {
        await this.#verifyPieces()
      }
      if (!this.destroyed && !this.private && !this.isSeeder && this.#selections.length)
        await this.#reuseLocalPieces(store)
    }
    this.#onStore()
  }

  async #reuseLocalPieces(store: ChunkStore): Promise<void> {
    for (const source of this.client.torrents ?? []) {
      if (this.destroyed || this.isSeeder) break
      if (
        source === this ||
        !source.ready ||
        source.destroyed ||
        source.private ||
        !source.#verified ||
        !related(this, source)
      )
        continue
      const v2 = this.#v2Roots && source.#v2Roots
      const candidates = reuseCandidates(
        source,
        this,
        v2 ?? source._hashes,
        v2 ? this.#v2Roots! : this._hashes
      )
      for await (const { index, data, payload } of candidates) {
        if (this.destroyed || source.destroyed) break
        if (!(await verifyPiece(this, this._hashes, this.#v2Roots, index, data))) continue
        if (store.canReuse && !(await store.canReuse(index))) continue
        if (this.destroyed) return
        await new Promise<void>((resolve, reject) =>
          this.store!.put(index, data, (err) => (err ? reject(err) : resolve()))
        )
        if (this.destroyed) return
        this.reusedBytes += payload
        this.#markVerified(index)
      }
    }
  }

  async #verifyPieces(): Promise<void> {
    const store = this.store
    if (!store) throw new Error('Missing torrent store')
    const count = this._hashes.length
    const limit = Math.min(count, Math.max(1, this.client.platform.fsConcurrency))
    let next = 0
    const worker = async (): Promise<void> => {
      while (!this.destroyed && next < count) {
        const index = next++
        const opts = index === count - 1 ? { length: this.lastPieceLength } : {}
        const buf = await new Promise<Uint8Array | undefined>((resolve) => {
          store.get(index, opts, (err, data) => resolve(err ? undefined : data))
        })
        if (this.destroyed) return
        const verified =
          buf &&
          (await verifyPiece(this, this._hashes, this.#v2Roots, index, buf).catch(() => false))
        if (this.destroyed) return
        if (verified) this.#markVerified(index)
        else this.#markUnverified(index)
      }
    }
    await Promise.all(Array.from({ length: limit }, worker))
  }

  #newPiece(index: number): Piece {
    const len = index === this._hashes.length - 1 ? this.lastPieceLength : this.pieceLength
    return new Piece(len, this.#padding.get(index))
  }

  /** Withdraw a verified piece after storage eviction. Selected pieces are requested again. */
  invalidatePiece(index: number): void {
    if (!this.ready || this.destroyed) throw new Error('Torrent is not ready')
    if (!Number.isInteger(index) || index < 0 || index >= this.pieces.length)
      throw new RangeError('Invalid piece index')
    if (!this.bitfield!.get(index)) return

    const wasSeeder = this.isSeeder
    this.#markUnverified(index)
    this.done = false
    if (wasSeeder) this.discovery?.update?.()
    this.#verifiedCursors = new WeakMap()
    this.#scheduler.reset()
    const superSeed = this.superSeed
    this.#superSeed = undefined
    for (const wire of this.wires.slice()) {
      if (wire.destroyed || wire.type === 'webSeed') continue
      if (superSeed || !wire.peerExtendedMapping['lt_donthave']) wire.destroy()
      else {
        wire.lt_donthave!.donthave(index)
        this.#updateWireInterest(wire)
      }
    }
    this.#checkIdle()
    this.#deferUpdate()
  }

  #markUnverified(index: number): void {
    this.pieces[index] = this.#newPiece(index)
    if (this.bitfield!.get(index)) this.#verified--
    this.bitfield!.set(index, false)
    for (const file of this.files) {
      if (file.done && file.includes(index)) file.done = false
    }
  }

  #markAllVerified(): void {
    for (let index = 0; index < this.pieces.length; index++) {
      this.#markVerified(index)
    }
  }

  #markVerified(index: number): void {
    if (!this.bitfield!.get(index)) this.#verified++
    this.pieces[index] = null
    this._critical[index] = 0
    this.bitfield!.set(index, true)
    this.emit('verified', index)
  }

  #hasAllPieces(): boolean {
    for (let index = 0; index < this.pieces.length; index++) {
      if (!this.bitfield!.get(index)) return false
    }
    return true
  }

  #onStore(): void {
    if (this.destroyed) return
    if (this.#superSeedRequested && this.isSeeder)
      this.#superSeed = new SuperSeed(this.rarityMap!, this.pieces.length)
    this.#syncPartialSeed(this.#hasWork())
    this.#debug('on store')
    this.#startDiscovery()
    this.ready = true
    this.emit('ready')
    this.wires.forEach((wire) => {
      if (!wire.destroyed) this.#onWireWithMetadata(wire)
    })
    this.#update()
    this.#checkDone()
  }

  // Invalidation resets the cursors for all overlapping files and selections.
  #rangeVerified(range: File | SelectionItem, from: number, to: number): boolean {
    const start = this.#verifiedCursors.get(range) ?? from
    let index = start
    while (index <= to && this.bitfield!.get(index)) index++
    if (index > start) this.#verifiedCursors.set(range, index)
    return index > to
  }

  #checkDone(): boolean {
    if (this.destroyed) return false
    for (const file of this.files) {
      if (file.done) continue
      if (this.#rangeVerified(file, file._startPiece, file._endPiece)) {
        file.done = true
        file.emit('done')
      }
    }
    const done = this.files.every((file) => file.done)
    if (!this.done && done) {
      this.done = true
      this.#syncPartialSeed(false)
      this.#debug(`torrent done: ${this.infoHash}`)
      this.emit('done')
      if (!this.destroyed && this.discovery) this.discovery.complete()
    }
    this.#checkIdle()
    return done
  }

  #hasWork(): boolean {
    for (let i = 0; i < this.#selections.length; i++) {
      const next = this.#selections.get(i)
      if (next && !this.#rangeVerified(next, next.from, next.to)) return true
    }
    return false
  }

  #syncPartialSeed(hasWork: boolean): void {
    const partial = !hasWork && this.#verified > 0 && !this.isSeeder && !this.done
    if (partial === this.#partialSeed) return
    this.#partialSeed = partial
    for (const wire of this.wires) {
      if (wire.destroyed || wire.type === 'webSeed') continue
      wire.extendedHandshake['upload_only'] = Number(partial)
      if (wire._extendedHandshakeSent) wire._sendExtendedHandshake()
      this.#updateWireInterest(wire)
    }
  }

  #checkIdle(): void {
    if (this.destroyed || !this.ready) return
    const hasWork = this.#hasWork()
    this.#syncPartialSeed(hasWork)
    if (hasWork) {
      this._idleEmitted = false
    } else if (!this._idleEmitted) {
      this._idleEmitted = true
      this.emit('idle')
    }
  }

  /** Return one complete BEP 49 item as validated metainfo without adding it. */
  async feedItem(index: number): Promise<Uint8Array> {
    if (!this.ready || this.destroyed) throw new Error('Torrent is not ready')
    const file = this.files[index]
    if (!file || !this.feed?.items.includes(index)) throw new Error('Not a feed item')
    if (file.length > 64 << 20) throw new Error('Feed item too large')
    if (!file.done) throw new Error('Feed item is incomplete')
    const data = new Uint8Array(await file.arrayBuffer())
    if ((await hash(data, 'hex')) !== file.attributes?.sha1)
      throw new Error('Feed item SHA-1 mismatch')
    const meta = parseTorrentSync(data)
    if (
      !meta.info ||
      !Number.isSafeInteger(meta.pieceLength) ||
      meta.pieceLength! <= 0 ||
      (meta.info.pieces &&
        meta.info.pieces.length !== 20 * Math.ceil(meta.length! / meta.pieceLength!))
    )
      throw new Error('Invalid feed item metainfo')
    return data
  }

  async load(
    input: AsyncIterable<Uint8Array> | ByteStream[],
    cb?: (err?: Error | null) => void
  ): Promise<void> {
    try {
      if (!this.ready && !this.destroyed) {
        await new Promise<void>((resolve) => {
          const finish = (): void => {
            this.off('ready', finish)
            this.off('close', finish)
            resolve()
          }
          this.once('ready', finish)
          this.once('close', finish)
        })
      }
      if (this.destroyed) throw new Error('torrent is destroyed')
      let streams: ByteStream[] = Array.isArray(input) ? input : [input]
      const sources =
        streams.length === this.files.length
          ? this.files
          : this.files.filter((file) => !file.attributes?.symlink)
      if ((this.v2FileLayout || this.#padding.size) && streams.length === sources.length) {
        const aligned: ByteStream[] = []
        let offset = 0
        for (const [index, file] of sources.entries()) {
          const gap = file.offset - offset
          if (gap > 0) aligned.push(() => [new Uint8Array(gap)])
          if (file.length > 0) {
            const stream = streams[index]
            if (!stream) throw new Error('Missing file stream')
            aligned.push(stream)
          }
          offset = file.offset + file.length
        }
        if (this.length > offset) aligned.push([new Uint8Array(this.length - offset)])
        streams = aligned
      }
      const length = this.pieces.length
        ? (this.pieces.length - 1) * this.pieceLength + this.lastPieceLength
        : 0
      await writeChunks(this.store, joinStreams(streams), this.pieceLength, length)
      if (this.destroyed) throw new Error('torrent is destroyed')
      this.#markAllVerified()
      this.#checkDone()
    } catch (err) {
      if (!cb) throw err
      return cb(err instanceof Error ? err : new Error(String(err)))
    }
    cb?.(null)
  }

  pause(): void {
    if (this.destroyed) return
    this.#debug('pause')
    this.paused = true
  }

  resume(): void {
    if (this.destroyed) return
    this.#debug('resume')
    this.paused = false
    this.#drain()
  }

  #debug(...args: unknown[]): void {
    if (typeof args[0] === 'string') {
      args[0] = `[${this.client.debugId}] [${this.#instanceDebugId}] ${args[0]}`
    }
    const log = debug as (...a: unknown[]) => void
    log(...args)
  }

  /** Current connection target after session sharing. */
  get peerLimit(): number {
    return Math.min(
      this.client.adaptivePeers ? this.#budget.target : this.client.maxConns,
      this.#grant
    )
  }

  #hasStream(): boolean {
    for (let i = 0; i < this.#selections.length; i++) {
      if (this.#selections.get(i)?.isStreamSelection) return true
    }
    return false
  }

  #reviewPeers(now: number): void {
    if (this.destroyed || this.paused || this.done || !this.ready) return
    const elapsed = now - this.#lastReview
    if (elapsed < 400) return
    this.#connector.review(now, this.#retiring)
    const rate = ((this.received - this.#lastReceived) * 1000) / elapsed
    this.#lastReceived = this.received
    this.#lastReview = now
    const available = this._peers.size
    const cap = this.client.downloadLimit ?? -1
    const saturated =
      (cap >= 0 && rate >= cap * 0.9) ||
      (this.#demand.playback && !!this.playbackBps && rate >= this.playbackBps)
    const remaining = this.pieces.length - this.#verified
    if (remaining <= 8 || this.#demand.playback) this.#rescueBlocks(now, remaining)
    if (this.client.adaptivePeers && this.#grant >= this.#budget.target) {
      const contributors =
        now - this.#started < 1000
          ? this.wires.filter((w) => w.downloaded >= 2 * Piece.BLOCK_LENGTH).length
          : 0
      this.#budget.sample(
        now - this.#started,
        rate,
        this.numPeers >= this.#budget.target,
        Math.min(available, remaining, this.client.peerPool?.limit ?? 128),
        contributors,
        saturated
      )
    }
    if (
      now < this.#nextRotation ||
      this.#retiring.size ||
      saturated ||
      remaining < this.peerLimit ||
      available <= this.peerLimit ||
      this.numPeers < this.peerLimit ||
      remaining * this.pieceLength < rate * 6
    )
      return
    this.#nextRotation = now + 3000
    const seeds = this.wires.filter((w) => w.isSeeder && w.type === 'tcpOutgoing')
    const best = Math.max(0, ...seeds.map((w) => w.downloadSpeed()))
    const slow = seeds.filter((w) => w.downloadSpeed() < best / 2 || w.downloadSpeed() < 250000)
    if (slow.length)
      this.#retire(
        slow,
        slow.length === seeds.length ? 1 : Math.max(1, Math.floor(this.peerLimit / 8))
      )
  }

  #retire(wires: PeerWire[], count: number): void {
    const candidates = wires
      .filter((w) => !this.#retiring.has(w) && w.type !== 'webSeed')
      .map((wire) => ({
        wire,
        speed: wire.downloadSpeed(),
        rank:
          this.#connector.priority.rank(wire.remoteAddress, wire.remotePort) ?? NEUTRAL_PRIORITY,
      }))
      .sort(
        (a, b) =>
          Number(b.wire.isSeeder) - Number(a.wire.isSeeder) || a.speed - b.speed || a.rank - b.rank
      )
    for (const { wire } of candidates.slice(0, count)) this.#retiring.set(wire, performance.now())
  }

  #applyGrant(grant: number): void {
    if (this.destroyed) return
    this.#grant = grant
    const excess = this.numPeers - this.peerLimit - this.#retiring.size
    if (excess > 0) this.#retire(this.wires, excess)
    for (const [wire, at] of this.#retiring) {
      if (!wire.requests.length || performance.now() - at >= 2000) {
        this.#retiring.delete(wire)
        wire.destroy()
      }
    }
    this.#drain()
  }

  #drain(): void {
    if (!this.destroyed && !this.paused && this.#connector.queued)
      this.#connector.drain(
        Math.min(
          this.peerLimit - this.#numConns,
          this.#connector.pending + (this.client.peerPool?.free ?? Infinity)
        )
      )
  }

  #validAddr(addr: string): boolean {
    let parts
    try {
      parts = addrToIPPort(addr)
    } catch {
      return false
    }
    const host = parts[0]
    const port = parts[1]
    return port > 0 && port < 65535 && !(host === '127.0.0.1' && port === this.client.torrentPort)
  }

  #isIPv4(addr: string): boolean {
    const IPv4Pattern =
      /^((?:[0-9]|[1-9][0-9]|1[0-9][0-9]|2[0-4][0-9]|25[0-5])[.]){3}(?:[0-9]|[1-9][0-9]|1[0-9][0-9]|2[0-4][0-9]|25[0-5])$/
    return IPv4Pattern.test(addr)
  }

  #destroyTorrent(err?: Error, opts?: TorrentDestroyOpts | null, cb?: (err?: Error) => void): void {
    if (this.destroyed) return
    this.destroyed = true
    this.client.peerPool?.remove(this.#demand)
    this.#retiring.clear()
    this.#pendingBlocks.clear()
    this.#xsController?.abort()
    this.#connector.reset()
    this.#debug('destroy')

    this.client.removeTorrentFromClient(this)

    if (this.#rechokeIntervalId) {
      clearInterval(this.#rechokeIntervalId)
      this.#rechokeIntervalId = null
    }

    if (this._noPeersIntervalId) {
      clearInterval(this._noPeersIntervalId)
      this._noPeersIntervalId = null
    }

    if (this.discovery) {
      this.discovery.destroy()
    }

    for (const peer of this._peers.values()) {
      peer.destroy()
    }

    const finish = (storeError?: Error): void => {
      if (storeError && !cb) this.emit('warning', storeError)
      if (err) {
        if (this.listenerCount('error') === 0) {
          this.client.emit('error', err)
        } else {
          this.emit('error', err)
        }
      }
      this.emit('close')
      cb?.(storeError)
    }
    const store = this.store
    if (!store) return queueMicrotask(finish)
    const destroyStore = opts?.destroyStore ?? this._destroyStoreOnDestroy
    const done = (error?: Error): void => queueMicrotask(() => finish(error))
    if (destroyStore && store.destroy) store.destroy(done)
    else store.close(done)
  }

  destroyWithError(err: Error, cb?: () => void): void {
    this.#destroyTorrent(err, undefined, cb)
  }

  destroy(
    opts?: TorrentDestroyOpts | Error | null | ((err?: Error) => void),
    cb?: (err?: Error) => void
  ): void {
    if (typeof opts === 'function') return this.destroy(null, opts)
    if (opts instanceof Error) {
      this.#destroyTorrent(opts, undefined, cb)
      return
    }
    this.#destroyTorrent(undefined, opts ?? undefined, cb)
  }

  addPeer(peer: string, source?: PeerSource, useV2 = false): boolean {
    if (this.destroyed) throw new Error('torrent is destroyed')
    if (!this.infoHash) throw new Error('addPeer() must not be called before the `infoHash` event')

    if (this.private && source !== Peer.SOURCE_TRACKER) return false
    let host: string | undefined
    try {
      const parts = addrToIPPort(peer)
      host = parts[0]
    } catch {
      this.#debug('ignoring peer: invalid %s', peer)
      this.emit('invalidPeer', peer)
      return false
    }

    if (this.client.blocked && host && this.client.blocked.contains(host)) {
      this.#debug('ignoring peer: blocked %s', peer)
      this.emit('blockedPeer', peer)
      return false
    }

    const type = this.client.utp && this.#isIPv4(host) ? 'utp' : 'tcp'
    const wasAdded = !!this.#addPeer(peer, type, source ?? 'manual', useV2 && !!this.infoHashV2)

    if (wasAdded) this.emit('peer', peer)
    else this.emit('invalidPeer', peer)
    return wasAdded
  }

  removePeer(peer: string | Peer): void {
    const id = typeof peer === 'string' ? peer : peer.id
    const peerObj = typeof peer === 'string' ? this._peers.get(id) : peer
    if (!peerObj) return
    peerObj.destroy()

    if (this.destroyed) return

    this.#debug('removePeer %s', id)

    if (this._peers.has(id)) {
      this._peers.delete(id)
      this.#connector.remove(peerObj)
    }

    this.#drain()
  }

  addWebSeed(urlOrConn: string | (Wire & { connId: string })): void {
    if (this.destroyed) throw new Error('torrent is destroyed')

    let id: string
    let conn: Wire & { connId: string }

    if (typeof urlOrConn === 'string') {
      id = urlOrConn

      if (!/^https?:\/\/.+/.test(id)) {
        this.emit('warning', new Error(`ignoring invalid web seed: ${id}`))
        this.emit('invalidPeer', id)
        return
      }

      if (this._peers.has(id)) {
        this.emit('warning', new Error(`ignoring duplicate web seed: ${id}`))
        this.emit('invalidPeer', id)
        return
      }

      conn = new WebConn(id, this)
    } else if (urlOrConn && typeof urlOrConn.connId === 'string') {
      conn = urlOrConn
      id = conn.connId

      if (this._peers.has(id)) {
        this.emit('warning', new Error(`ignoring duplicate web seed: ${id}`))
        this.emit('invalidPeer', id)
        return
      }
    } else {
      this.emit(
        'warning',
        new Error('addWebSeed must be passed a string or connection object with id property')
      )
      return
    }

    this.#debug('add web seed %s', id)

    const newPeer = Peer.createWebSeedPeer(conn, id, this, this.client.throttleGroups)

    this.#registerPeer(newPeer)

    this.emit('peer', id)
  }

  removeWebSeed(url: string): void {
    this.removePeer(url)
  }

  select(start: number, end: number, priority?: number, notify?: () => void): void {
    this.#select(start, end, priority ?? 0, notify ?? null, false)
  }

  deselect(start: number, end: number): void {
    this.#deselect(start, end, false)
  }

  /** Piece range for streaming reads (FileIterator); marks selection as stream-scoped. */
  selectStreamPieces(start: number, end: number, urgent = false): void {
    this.#select(start, end, urgent ? 2 : 1, null, true)
  }

  deselectStreamPieces(start: number, end: number): void {
    this.#deselect(start, end, true)
  }

  /** Snapshot of non-stream piece intervals (for tests / diagnostics). */
  getPieceSelectionRanges(): Array<{ from: number; to: number }> {
    return this.#selections.toArray()
  }

  critical(start: number, end: number): void {
    if (this.destroyed) throw new Error('torrent is destroyed')
    for (let i = start; i <= end; ++i) {
      this._critical[i] = 1
    }
    this.#update()
  }

  #select(
    start: number,
    end: number,
    priority: number,
    notify?: (() => void) | null,
    isStreamSelection?: boolean
  ): void {
    if (this.destroyed) return
    if (start > end) return
    const stream = isStreamSelection ?? false
    this.#selections.insert({
      from: start,
      to: end,
      offset: 0,
      priority,
      ...(notify != null ? { notify } : stream ? { notify: () => {} } : {}),
      isStreamSelection: stream,
    })
    if (this.partialSeed) this.#syncPartialSeed(this.#hasWork())
    this.#update()
  }

  #deselect(start: number, end: number, isStreamSelection?: boolean): void {
    if (this.destroyed) return
    this.#selections.remove({ from: start, to: end, isStreamSelection: isStreamSelection ?? false })
    if (this.ready) {
      this.#syncPartialSeed(this.#hasWork())
      this.#deferUpdate()
    }
  }
}
