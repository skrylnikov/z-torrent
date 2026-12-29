import { addrToIPPort } from '../utils/addr-ip-port.js'

import { Peer, type PeerSource } from './peer.js'
import { NEUTRAL_PRIORITY, PeerPriority } from './peer-priority.js'
import { TransportRoute, HEAD_START, type Transport } from './transport-route.js'
import type { ZTorrentClient } from './torrent-types.js'

const RECONNECT_WAIT = [1_000, 5_000, 15_000]

const DIAL_TIMEOUT = 8000
const ROUTE_TTL = 600_000
const histories = new WeakMap<ZTorrentClient, Map<string, TransportRoute>>()

export class PeerConnector {
  readonly priority = new PeerPriority()
  #queue: { peer: Peer; batch: number; rank: number }[] = []
  #dirty = false
  #pending = new Map<Peer, () => void>()
  #routes: Map<string, TransportRoute>
  #active = new Map<Peer, { at: number; bytes: number; slow: boolean; cancel?: () => void }>()
  #epoch = 0

  constructor(
    private readonly client: ZTorrentClient,
    private readonly addPeer: (
      addr: string,
      type: string,
      source: PeerSource,
      useV2: boolean,
      retries: number
    ) => Peer | null,
    private readonly debug: (...args: unknown[]) => void,
    private readonly register: (peer: Peer) => void,
    private readonly rendezvous?: (addr: string, v2: boolean) => void
  ) {
    this.#routes = histories.get(client) ?? new Map<string, TransportRoute>()
    histories.set(client, this.#routes)
  }

  enqueue(peer: Peer): void {
    const rank = this.priority.rank(...addrToIPPort(peer.addr!)) ?? NEUTRAL_PRIORITY
    this.#queue.push({ peer, batch: Math.floor(performance.now() / 250), rank })
    this.#dirty = true
  }

  remove(peer: Peer): void {
    this.#pending.get(peer)?.()
  }

  reset(): void {
    this.#epoch++
    this.#queue.length = 0
    for (const cancel of this.#pending.values()) cancel()
    for (const state of this.#active.values()) state.cancel?.()
    this.#active.clear()
  }

  get queued(): boolean {
    return this.#queue.length > 0
  }

  get pending(): number {
    return this.#pending.size
  }

  drain(capacity: number): void {
    if (!this.client.platform.connectPeer) return
    if (this.#dirty && this.#pending.size < capacity) {
      // Keep older batches ahead of new arrivals to avoid starvation.
      this.#queue.sort((a, b) => a.batch - b.batch || b.rank - a.rank)
      this.#dirty = false
    }
    while (this.#queue.length && this.#pending.size < capacity) {
      const { peer } = this.#queue.shift()!
      if (!peer.destroyed) this.#dial(peer)
    }
  }

  #dial(peer: Peer, probe?: Transport): void {
    const epoch = this.#epoch
    const addr = peer.addr!
    const [host, port] = addrToIPPort(addr)
    const dual = this.client.utp && (probe != null || peer.type === Peer.TYPE_UTP_OUTGOING)
    const route = this.#routes.get(addr)
    const known = dual && route && performance.now() - route.learned < ROUTE_TTL ? route : undefined
    const first = probe ?? (peer.holepunch ? 'utp' : (known?.preference() ?? 'tcp'))
    const attempts = new Set<Peer>()
    const previous = this.#active.get(peer)
    const bytes = peer.wire?.downloaded
    let fallback: Transport | undefined =
      dual && !probe && !peer.holepunch ? (first === 'tcp' ? 'utp' : 'tcp') : undefined
    let timer: ReturnType<typeof setTimeout> | undefined

    const cancel = (): void => {
      this.#pending.delete(peer)
      if (previous) delete previous.cancel
      clearTimeout(timer)
      for (const candidate of attempts) {
        attempts.delete(candidate)
        candidate.destroy()
      }
    }
    const next = (): void => {
      if (fallback) {
        clearTimeout(timer)
        const type = fallback
        fallback = undefined
        attempt(type)
      } else if (!attempts.size) {
        cancel()
        if (probe) return
        peer.destroy(undefined, !!peer.simultaneous)
        if (peer.holepunch) return
        if (dual && !peer.retries && epoch === this.#epoch) this.rendezvous?.(addr, peer.useV2)
        this.#retry(peer, dual, epoch)
      }
    }
    const attempt = (type: Transport): void => {
      this.debug('%s connect attempt to %s', type, addr)
      const start = performance.now()
      const candidate = Peer._createOutgoingPeer(
        addr,
        peer.swarm!,
        type === 'tcp' ? 'tcpOutgoing' : 'utpOutgoing',
        peer.throttleGroups!,
        peer.source,
        { useV2: peer.useV2, connectTimeoutTcp: DIAL_TIMEOUT, connectTimeoutUtp: DIAL_TIMEOUT }
      )
      candidate.retries = peer.retries
      attempts.add(candidate)
      candidate.dialResult = (accepted) => {
        if (!attempts.delete(candidate)) return
        if (!accepted) {
          if (known) known[type].failures = Math.min(4, known[type].failures + 1)
          return next()
        }
        cancel()
        if (probe && (peer.wire?.downloaded !== bytes || !this.#waiting(peer))) {
          candidate.destroy(undefined, true)
          return
        }
        this.#active.delete(peer)
        peer.destroy(undefined, true)
        const incoming = peer.simultaneous
        if (incoming?.connected) {
          // Both ends keep the connection initiated by the smaller peer ID.
          if (this.client.peerId > candidate.wire!.peerId!) {
            candidate.destroy(undefined, true)
            return
          }
          incoming.destroy(undefined, true)
        }
        this.register(candidate)
        if (dual) {
          const history = known ?? new TransportRoute()
          history.success(type, performance.now() - start)
          this.#routes.delete(addr)
          if (this.#routes.size >= 1024) this.#routes.delete(this.#routes.keys().next().value!)
          this.#routes.set(addr, history)
          this.#active.set(candidate, { at: performance.now(), bytes: 0, slow: false })
        }
        candidate.once('disconnect', () => {
          const state = this.#active.get(candidate)
          if (dual && !state) return
          state?.cancel?.()
          this.#active.delete(candidate)
          this.#retry(candidate, dual, epoch)
        })
      }
      try {
        const conn = this.client.platform.connectPeer!({ host, port }, type, this.client)
        if (!conn) return candidate.destroy()
        candidate.conn = conn
        conn.once('error', (err) => candidate.destroy(err))
        conn.once('close', () => candidate.destroy())
        conn.once('connect', () => {
          candidate._handshakeTimeout = Math.max(1, DIAL_TIMEOUT - (performance.now() - start))
          candidate.onConnect()
        })
        candidate.startConnectTimeout()
      } catch (error) {
        candidate.destroy(error as Error)
      }
    }

    if (previous) previous.cancel = cancel
    else this.#pending.set(peer, cancel)
    if (fallback) {
      const delay = Math.min(
        HEAD_START,
        Math.max(100, 2 * (known?.[first].handshake ?? HEAD_START))
      )
      timer = setTimeout(next, delay)
      timer.unref?.()
    }
    attempt(first)
  }

  #waiting(peer: Peer): boolean {
    return (this.client.downloadLimit ?? -1) < 0 && !!peer.wire?.requests.length
  }

  review(now: number, retiring: ReadonlyMap<unknown, number>): void {
    for (const [peer, state] of this.#active) {
      const elapsed = now - state.at
      if (elapsed < 3000 || !peer.wire) continue
      const bytes = peer.wire.downloaded - state.bytes
      state.bytes = peer.wire.downloaded
      state.at = now
      const route = this.#routes.get(peer.addr!)
      if (!route || !this.client.utp || !this.#waiting(peer) || retiring.has(peer.wire)) {
        state.slow = false
        continue
      }
      const type = peer.type === 'tcpOutgoing' ? 'tcp' : 'utp'
      const slow = route.sample(type, (bytes * 1000) / elapsed, state.slow)
      if (slow && state.slow && !state.cancel && now - route.lastProbe >= 60000) {
        route.lastProbe = now
        this.#dial(peer, type === 'tcp' ? 'utp' : 'tcp')
      }
      state.slow = slow
    }
  }

  #retry(peer: Peer, dual: boolean, epoch: number): void {
    const ms = RECONNECT_WAIT[peer.retries]
    if (ms === undefined || epoch !== this.#epoch) return
    const timeout = setTimeout(() => {
      if (epoch !== this.#epoch) return
      const type = dual && this.client.utp ? 'utp' : 'tcp'
      this.addPeer(peer.addr!, type, peer.source!, peer.useV2, peer.retries + 1)
    }, ms)
    timeout.unref?.()
  }
}
