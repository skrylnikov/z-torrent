import { addrToIPPort } from '../utils/addr-ip-port.js'

import { Peer, type PeerConnection, type PeerSource } from './peer.js'
import type { ZTorrentClient } from './torrent-types.js'

const RECONNECT_WAIT = [1_000, 5_000, 15_000]

export class PeerConnector {
  #queue: Peer[] = []
  #pending = new Set<Peer>()
  #epoch = 0

  constructor(
    private readonly client: ZTorrentClient,
    private readonly addPeer: (
      addr: string,
      type: string,
      source: PeerSource,
      useV2: boolean
    ) => Peer | null,
    private readonly debug: (...args: unknown[]) => void
  ) {}

  enqueue(peer: Peer): void {
    this.#queue.push(peer)
  }

  remove(peer: Peer): void {
    this.#pending.delete(peer)
  }

  reset(): void {
    this.#epoch++
    this.#queue.length = 0
    this.#pending.clear()
  }

  get queued(): boolean {
    return this.#queue.length > 0
  }

  get pending(): number {
    return this.#pending.size
  }

  drain(capacity: number): void {
    if (!this.client.platform.connectPeer) return
    while (this.#queue.length && this.#pending.size < capacity) this.#connect()
  }

  #connect(): void {
    const platform = this.client.platform

    if (!platform.connectPeer) return

    let peer = this.#queue.shift()
    while (peer?.destroyed) peer = this.#queue.shift()
    if (!peer) return
    const epoch = this.#epoch

    this.debug('%s connect attempt to %s', peer.type, peer.addr)

    const parts = addrToIPPort(peer.addr!)
    const type = this.client.utp && peer.type === Peer.TYPE_UTP_OUTGOING ? 'utp' : 'tcp'
    let conn: PeerConnection | null
    try {
      conn = platform.connectPeer({ host: parts[0], port: parts[1] }, type, this.client)
    } catch (error) {
      peer.destroy(error as Error)
      if (type === 'utp') this.addPeer(peer.addr!, 'tcp', peer.source!, peer.useV2)
      return
    }

    if (!conn) return peer.destroy()
    this.#pending.add(peer)
    peer.conn = conn

    let connected = false
    conn.once('connect', () => {
      this.#pending.delete(peer)
      connected = true
      if (epoch === this.#epoch && !peer.destroyed) peer.onConnect()
    })
    conn.once('error', (err: Error) => {
      peer.destroy(err)
    })
    peer.startConnectTimeout()

    conn.once('close', () => {
      if (!connected) peer.destroy()
      if (epoch !== this.#epoch) return

      if (!connected && peer.type === Peer.TYPE_UTP_OUTGOING) {
        this.addPeer(peer.addr!, 'tcp', peer.source!, peer.useV2)
        return
      }

      if (peer.retries >= RECONNECT_WAIT.length) {
        this.debug('conn %s closed: retry limit reached', peer.addr)
        return
      }

      const ms = RECONNECT_WAIT[peer.retries]
      this.debug(
        'conn %s closed: will re-add to queue in %sms (attempt %s)',
        peer.addr,
        ms,
        peer.retries + 1
      )

      const reconnectTimeout = setTimeout(() => {
        if (epoch !== this.#epoch) return
        const type = this.client.utp && peer.type === Peer.TYPE_UTP_OUTGOING ? 'utp' : 'tcp'
        const newPeer = this.addPeer(peer.addr!, type, peer.source!, peer.useV2)
        if (newPeer) newPeer.retries = peer.retries + 1
      }, ms)
      reconnectTimeout.unref?.()
    })
  }
}
