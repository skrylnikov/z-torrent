import { randomBytes } from 'node:crypto'

import { publicAddress } from '@z-torrent/core/utils'

import {
  encodeSigData,
  encodeValue,
  decodeValue,
  type DhtValue,
  decodeNodes,
  decodePeer,
  type KRpcMessage,
  type KRpcNode,
  type KRpcPeer,
} from './codec.js'
import { validId } from './identity.js'
import { verifyItem } from './publication.js'
import { RoutingTable } from './routing-table.js'
import type { KRpc } from './rpc.js'
import { loopback } from './sample.js'

type Item = { v: DhtValue; k: Buffer; seq: number; sig: Buffer }
type Candidate = Partial<Pick<NonNullable<KRpcMessage['a']>, 'v' | 'k' | 'seq' | 'sig' | 'salt'>>
export type TopicListener = (item: Item) => void

/** BEP 50 overlay for one BEP 44 publisher. Only rendezvous uses the mainline DHT. */
export class Topic {
  readonly listeners = new Set<TopicListener>()
  readonly #routes: RoutingTable
  readonly #tokens = new Map<string, { host: string; expires: number }>()
  readonly #pending = new Map<string, KRpcNode>()
  readonly #visited = new Set<string>()
  readonly #active = new Set<string>()
  readonly #refresh: NodeJS.Timeout
  readonly #retry: NodeJS.Timeout
  #latest?: Item
  #closed = false
  publication?: NodeJS.Timeout

  constructor(
    private readonly rpc: KRpc,
    readonly target: Buffer,
    private readonly key: Buffer,
    private readonly salt: Buffer,
    private readonly allowed: (hash: string, seq: number) => boolean
  ) {
    this.#routes = new RoutingTable(rpc.id, 8, 3, 1)
    this.#bootstrap()
    this.#retry = setTimeout(() => {
      if (!this.#routes.count()) this.#bootstrap()
    }, 2000).unref()
    this.#refresh = setInterval(() => {
      this.#visited.clear()
      this.#forward()
      this.#bootstrap()
    }, 300_000).unref()
  }

  #current(): Item | undefined {
    const item = this.#latest
    if (item && 'ih' in item.v && !this.allowed(item.v.ih.toString('hex'), item.seq)) return
    return item
  }

  #bootstrap(): void {
    const info_hash = this.target
    const contacts = new RoutingTable(info_hash, 8)
    this.rpc.closest(
      info_hash,
      { q: 'get_peers', a: { info_hash } },
      ({ r }, peer) => {
        if (this.#closed) return false
        if (!r || !validId(r.id, peer.host)) return true
        if (r.token) contacts.add({ ...peer, id: r.id, token: r.token })
        for (const raw of r.values ?? []) {
          const node = decodePeer(raw)
          if (node) this.#discover(node, peer.host)
        }
        return true
      },
      () => {
        if (this.#closed || !contacts.count()) return
        const port = this.rpc.address().port
        this.rpc.queryAll(
          contacts.closest(info_hash, 8),
          { q: 'announce_peer', a: { info_hash, port, implied_port: 1 } },
          null,
          () => {}
        )
      }
    )
  }

  #discover(node: KRpcNode, from: string): void {
    if (!publicAddress(node.host) && !(loopback(from) && loopback(node.host))) return
    const address = node.host + '/' + node.port
    if (this.#visited.size >= 64 || this.#visited.has(address)) return
    this.#visited.add(address)
    this.#pending.set(address, node)
    this.#pump()
  }

  #forward(): void {
    for (const node of this.#routes.toArray()) this.#pending.set(node.host + '/' + node.port, node)
    this.#pump()
  }

  #pump(): void {
    for (const [address, node] of this.#pending) {
      if (this.#closed || this.#active.size >= 4) return
      if (this.#active.has(address)) continue
      this.#pending.delete(address)
      this.#active.add(address)
      const done = (): void => {
        this.#active.delete(address)
        this.#pump()
      }
      const c = this.target
      const a = { target: c, ...(this.#latest && { seq: this.#latest.seq }) }
      this.rpc.query(node, { c, q: 'get', a }, (err, reply) => {
        const r = reply?.r
        if (this.#closed) return
        if (
          err ||
          !r ||
          !validId(r.id, node.host) ||
          r.id.equals(this.rpc.idFor?.(node.host) ?? this.rpc.id)
        ) {
          if (node.id) this.#routes.remove(node.id, node.host)
          return done()
        }
        this.#routes.add({ host: node.host, port: node.port, id: r.id })
        if (r.v) this.accept(r)
        for (const family of [4, 6] as const) {
          const raw = family === 4 ? r.nodes : r.nodes6
          if (!raw) continue
          for (const next of decodeNodes(raw, 20, family).slice(0, 8))
            if (validId(next.id, next.host)) this.#discover(next, node.host)
        }
        const latest = this.#current()
        if (
          !r.v &&
          latest &&
          (r.seq ?? -1) < latest.seq &&
          r.token?.length &&
          r.token.length <= 128
        ) {
          const put = {
            ...latest,
            token: r.token,
            ...(this.salt.length && { salt: this.salt }),
          }
          this.rpc.query(node, { c, q: 'put', a: put }, done)
        } else done()
      })
    }
  }

  listen(listener: TopicListener): void {
    const initial = this.#latest
    this.listeners.add(listener)
    queueMicrotask(() => {
      const latest = this.#current()
      if (latest && latest === initial && this.listeners.has(listener)) listener(latest)
    })
  }

  accept({ v, k, seq, sig, salt }: Candidate): number {
    if (
      this.#closed ||
      !v ||
      !Number.isSafeInteger(seq) ||
      !k?.equals(this.key) ||
      !sig ||
      seq === undefined ||
      seq < 0 ||
      (salt && !salt.equals(this.salt))
    )
      return 203
    const encoded = encodeValue(v)
    if (encoded.length > 1000) return 205
    if (this.#latest && seq <= this.#latest.seq) return 302
    if (
      !verifyItem(sig, encodeSigData({ v, seq, ...(this.salt.length && { salt: this.salt }) }), k)
    )
      return 206
    if ('ih' in v && !this.allowed(v.ih.toString('hex'), seq)) return 203
    this.#latest = { v: decodeValue(Buffer.from(encoded)), k: this.key, seq, sig: Buffer.from(sig) }
    this.#forward()
    for (const listener of this.listeners) listener(this.#latest)
    return 0
  }

  reply(query: KRpcMessage, peer: KRpcPeer): void {
    const { q, a } = query
    if (!a || !validId(a.id, peer.host)) return
    if (q === 'ping') return this.rpc.response(peer, query, {})
    if (q === 'put') {
      const token = a.token && this.#tokens.get(a.token.toString('hex'))
      if (
        !token ||
        token.host !== peer.host ||
        token.expires <= Date.now() ||
        !(a.salt ?? Buffer.alloc(0)).equals(this.salt)
      )
        return this.rpc.error(peer, query, [203, 'Invalid token or salt'])
      const code = a.cas !== undefined && a.cas !== this.#latest?.seq ? 301 : this.accept(a)
      if (code) return this.rpc.error(peer, query, [code, 'Topic update rejected'])
      return this.rpc.response(peer, query, {})
    }
    if (!a.target || a.target.length !== 20 || (q !== 'get' && q !== 'find_node')) return
    if (q === 'get' && !a.target.equals(this.target)) return
    const nodes = this.#routes.closest(a.target, 8).filter((node) => !node.id.equals(a.id))
    if (q === 'find_node') return this.rpc.response(peer, query, {}, nodes)
    const token = randomBytes(16)
    if (this.#tokens.size >= 256) this.#tokens.delete(this.#tokens.keys().next().value!)
    this.#tokens.set(token.toString('hex'), { host: peer.host, expires: Date.now() + 600_000 })
    const latest = this.#current()
    const data = latest && (a.seq ?? -1) >= latest.seq ? { seq: latest.seq } : latest
    const includeNodes = !data || !('v' in data) || encodeValue(data.v).length <= 640
    this.rpc.response(peer, query, { token, ...data }, includeNodes ? nodes : [])
    if (!this.#routes.get(a.id, peer.host)) this.#discover({ ...peer, id: a.id }, peer.host)
  }

  close(): void {
    this.#closed = true
    clearTimeout(this.publication)
    clearTimeout(this.#retry)
    clearInterval(this.#refresh)
    this.listeners.clear()
  }
}
