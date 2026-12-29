import Debug from 'debug'
import { EventEmitter } from 'eventemitter3'
import { LRUCache } from 'lru-cache'
import type { WebSocket } from 'ws'

import { arrayRemove, randomOrder } from '@z-torrent/core/utils'

const debug = Debug('@z-torrent/node:tracker:swarm')

export interface PeerData {
  type: 'http' | 'udp' | 'ws'
  complete: boolean
  partial?: boolean
  peerId: string
  ip?: string | undefined
  port?: number | undefined
  socket?: WebSocket & {
    infoHashes?: string[]
    destroyed?: boolean
    onSend?: (err?: Error | null) => void
  }
}

interface AnnounceParams {
  type: 'http' | 'udp' | 'ws'
  event: 'started' | 'stopped' | 'completed' | 'update' | 'paused'
  numwant: number
  peer_id: string
  addr?: string | undefined
  ip?: string | undefined
  port?: number | undefined
  left?: number
  socket?: WebSocket
}

interface AnnounceResponse {
  complete: number
  incomplete: number
  peers: PeerData[]
}

interface ScrapeResponse {
  downloaded: number
  downloaders: number
  complete: number
  incomplete: number
}

interface ServerLike {
  peersCacheLength?: number | undefined
  peersCacheTtl?: number | undefined
}

/**
 * LRU peer map with the same surface as the former `lru` package:
 * `length`, `keys`, `get` / `set` / `peek` / `delete`, and `evict` events.
 */
class PeersCache extends EventEmitter {
  readonly #cache: LRUCache<string, PeerData>

  constructor(max: number, ttlMs: number, onEvictOrExpire: (peer: PeerData, id: string) => void) {
    super()
    this.#cache = new LRUCache<string, PeerData>({
      max,
      ttl: ttlMs,
      // Run after the triggering `set()` finishes so eviction + insert are atomic
      // (matches ordering assumptions of WS announce / offer relay).
      disposeAfter: (peer, id, reason) => {
        if (reason !== 'evict' && reason !== 'expire') return
        onEvictOrExpire(peer, id)
        this.emit('evict', { key: id, value: peer })
      },
    })
  }

  get length(): number {
    return this.#cache.size
  }

  /** Snapshot of keys (new array each read), like the old `lru` getter. */
  get keys(): string[] {
    return [...this.#cache.keys()]
  }

  get(id: string): PeerData | undefined {
    return this.#cache.get(id)
  }

  set(id: string, peer: PeerData): void {
    this.#cache.set(id, peer)
  }

  delete(id: string): void {
    this.#cache.delete(id)
  }

  peek(id: string): PeerData | undefined {
    return this.#cache.peek(id)
  }
}

export class Swarm {
  infoHash!: string
  complete!: number
  incomplete!: number
  #partial = 0
  #downloaded = 0
  peers!: PeersCache

  constructor(infoHash: string, server: ServerLike) {
    this.infoHash = infoHash
    this.complete = 0
    this.incomplete = 0

    this.peers = new PeersCache(
      server.peersCacheLength || 1000,
      server.peersCacheTtl || 20 * 60 * 1000,
      (peer, id) => {
        const params: AnnounceParams = {
          type: peer.type,
          event: 'stopped',
          numwant: 0,
          peer_id: peer.peerId,
        }
        this._onAnnounceStopped(params, peer, id)
        delete peer.socket
      }
    )
  }

  announce(
    params: AnnounceParams,
    cb: (err: Error | null, response?: AnnounceResponse) => void
  ): void {
    const id = params.type === 'ws' ? params.peer_id : params.addr!
    const peer = this.peers.get(id)

    if (params.event === 'started') {
      this._onAnnounceStarted(params, peer, id)
    } else if (params.event === 'stopped') {
      this._onAnnounceStopped(params, peer, id)
      if (!cb) return
    } else if (params.event === 'completed') {
      this._onAnnounceCompleted(params, peer, id)
    } else if (params.event === 'update') {
      this._onAnnounceUpdate(params, peer, id)
    } else if (params.event === 'paused') {
      this._onAnnouncePaused(params, peer, id)
    } else {
      cb(new Error('invalid event'))
      return
    }
    cb(null, {
      complete: this.complete,
      incomplete: this.incomplete,
      peers: this._getPeers(params),
    })
  }

  scrape(_params: unknown, cb: (err: null, response: ScrapeResponse) => void): void {
    cb(null, {
      downloaded: this.#downloaded,
      downloaders: this.incomplete - this.#partial,
      complete: this.complete,
      incomplete: this.incomplete,
    })
  }

  _onAnnounceStarted(params: AnnounceParams, peer: PeerData | undefined, id: string): void {
    if (peer) {
      debug('unexpected `started` event from peer that is already in swarm')
      return this._onAnnounceUpdate(params, peer, id)
    }

    if (params.event === 'completed') this.#downloaded++
    if (params.left === 0) this.complete += 1
    else this.incomplete += 1
    const partial = params.event === 'paused' && params.left !== 0
    if (partial) this.#partial++
    this.peers.set(id, {
      partial,
      type: params.type,
      complete: params.left === 0,
      peerId: params.peer_id,
      ip: params.ip,
      port: params.port,
      ...(params.socket ? { socket: params.socket } : {}),
    })
  }

  _onAnnounceStopped(_params: AnnounceParams, peer: PeerData | undefined, id: string): void {
    if (!peer) {
      debug('unexpected `stopped` event from peer that is not in swarm')
      return
    }

    if (peer.partial) this.#partial--
    if (peer.complete) this.complete -= 1
    else this.incomplete -= 1

    if (peer.socket && !peer.socket.destroyed) {
      const index = peer.socket.infoHashes!.indexOf(this.infoHash)
      arrayRemove(peer.socket.infoHashes!, index)
    }

    this.peers.delete(id)
  }

  _onAnnounceCompleted(params: AnnounceParams, peer: PeerData | undefined, id: string): void {
    if (!peer) {
      debug('unexpected `completed` event from peer that is not in swarm')
      return this._onAnnounceStarted(params, peer, id)
    }
    if (peer.complete) {
      debug('unexpected `completed` event from peer that is already completed')
      return this._onAnnounceUpdate(params, peer, id)
    }

    if (peer.partial) this.#partial--
    peer.partial = false
    this.#downloaded++
    this.complete += 1
    this.incomplete -= 1
    peer.complete = true
    this.peers.set(id, peer)
  }

  _onAnnounceUpdate(params: AnnounceParams, peer: PeerData | undefined, id: string): void {
    if (!peer) {
      debug('unexpected `update` event from peer that is not in swarm')
      return this._onAnnounceStarted(params, peer, id)
    }

    const complete = Number.isFinite(params.left) ? params.left === 0 : peer.complete
    const partial = !complete && params.event === 'paused'
    if (complete && !peer.complete) this.#downloaded++
    this.#partial += Number(partial) - Number(!!peer.partial)
    this.complete += Number(complete) - Number(peer.complete)
    this.incomplete += Number(peer.complete) - Number(complete)
    peer.partial = partial
    peer.complete = complete
    this.peers.set(id, peer)
  }

  _onAnnouncePaused(params: AnnounceParams, peer: PeerData | undefined, id: string): void {
    if (!peer) {
      debug('unexpected `paused` event from peer that is not in swarm')
      return this._onAnnounceStarted(params, peer, id)
    }

    this._onAnnounceUpdate(params, peer, id)
  }

  _getPeers(params: AnnounceParams): PeerData[] {
    const { numwant, peer_id: ownPeerId } = params
    const isWebRTC = !!params.socket
    const peers: PeerData[] = []
    for (const peerId of randomOrder(this.peers.keys)) {
      if (peers.length >= numwant) break
      const peer = this.peers.peek(peerId)
      if (!peer) continue
      if (isWebRTC && peer.peerId === ownPeerId) continue
      if ((isWebRTC && peer.type !== 'ws') || (!isWebRTC && peer.type === 'ws')) continue
      if (params.type === 'udp' && peer.ip?.includes(':') !== params.ip?.includes(':')) continue
      peers.push(peer)
    }
    return peers
  }
}
