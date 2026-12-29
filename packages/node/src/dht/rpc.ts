import { randomBytes } from 'node:crypto'
import { createSocket, type RemoteInfo, type Socket } from 'node:dgram'
import { lookup } from 'node:dns'
import { EventEmitter } from 'node:events'
import { isIPv4 } from 'node:net'

import bencode from 'bencode'

import { RoutingTable } from './routing-table.js'
import type { DHT, DHTOptions } from './client.js'
import {
  decodeMessage,
  decodeNodes,
  encodeNodes,
  toBuffer,
  validPort,
  type KRpcNode,
  type KRpcMessage,
  type KRpcQuery,
  type KRpcPeer,
} from './codec.js'

type Reply = (err: Error | null, message?: KRpcMessage, peer?: KRpcNode) => void
type Visit = (message: KRpcMessage, peer: KRpcNode) => boolean
type Done = (err: Error | null, hits: number) => void
type Job = { node: KRpcNode; query: KRpcQuery; cb: Reply }
type Request = Job & { address?: string; timer: NodeJS.Timeout }
type Events = {
  error: [Error]
  warning: [Error]
  listening: []
  node: [KRpcNode]
  query: [KRpcMessage, KRpcPeer]
  ping: [KRpcNode[], (dead: KRpcNode) => void]
}

function bootstrapNodes(opts: DHTOptions): KRpcNode[] {
  const seeds = opts.nodes ?? opts.bootstrap
  if (seeds === false) return []
  if (!seeds || seeds === true)
    return [
      { host: 'dht.transmissionbt.com', port: 6881 },
      { host: 'dht.libtorrent.org', port: 25401 },
      { host: 'router.bitcomet.com', port: 6881 },
    ]
  return (Array.isArray(seeds) ? seeds : [seeds]).map((seed) => {
    if (typeof seed !== 'string')
      return { host: seed.host, port: seed.port, ...(seed.id ? { id: toBuffer(seed.id) } : {}) }
    const [host, port] = seed.split(':')
    return { host: host!, port: Number(port) }
  })
}

export class Rpc extends EventEmitter<Events> {
  readonly id: Buffer
  readonly nodes: Pick<RoutingTable, 'metadata' | 'get' | 'closest' | 'toArray'> & {
    add(node: KRpcNode & { id: Buffer }): void
    remove(id: Buffer): void
  }
  readonly k: number
  readonly #readOnly: boolean
  readonly #socket: Socket
  readonly #bootstrap: KRpcNode[]
  readonly #limit: number
  readonly #background: number
  readonly #timeout: number
  readonly #requests = new Map<number, Request>()
  readonly #queue: Job[] = []
  #closed = false

  constructor(opts: DHTOptions, idLength = 20) {
    super()
    this.id = toBuffer(opts.id ?? opts.nodeId ?? randomBytes(idLength))
    if (this.id.length !== idLength) throw new Error('Invalid DHT node ID length')
    this.#limit = opts.concurrency ?? 16
    this.#background = opts.backgroundConcurrency ?? Math.max(1, Math.floor(this.#limit / 4))
    this.k = opts.k ?? 20
    this.#timeout = opts.timeout ?? 2000
    for (const n of [this.k, this.#limit, this.#background, this.#timeout]) {
      if (!Number.isSafeInteger(n) || n <= 0) throw new RangeError('Invalid DHT RPC limit')
    }
    this.#readOnly = opts.readOnly === true
    this.#bootstrap = bootstrapNodes(opts)
    const nodes = new RoutingTable(this.id, this.k, this.#limit)
    this.nodes = nodes
    nodes.on('ping', (older, candidate) => {
      this.emit('ping', older, (dead) => {
        if (dead.id) this.nodes.remove(dead.id)
        this.#learn(candidate.id, candidate)
      })
    })
    this.#socket = opts.socket ?? createSocket('udp4')
    this.#socket.on('listening', () => {
      if (!this.#closed) this.emit('listening')
    })
    this.#socket.on('error', (err: NodeJS.ErrnoException) => {
      this.emit(err.code === 'EADDRINUSE' || err.code === 'EACCES' ? 'error' : 'warning', err)
    })
    this.#socket.on('message', (data, remote) => this.#receive(data, remote))
  }

  bind(...args: Parameters<DHT['listen']>): void {
    const [port, address, cb] = args
    if (typeof port === 'function') this.#socket.bind(0, port)
    else if (typeof address === 'function') this.#socket.bind(port ?? 0, address)
    else this.#socket.bind(port, address, cb)
  }

  address(): ReturnType<Socket['address']> {
    return this.#socket.address()
  }

  destroy(cb: () => void): void {
    this.#closed = true
    const cancelled = new Error('DHT query cancelled')
    const jobs = [...this.#requests.values(), ...this.#queue]
    for (const request of this.#requests.values()) clearTimeout(request.timer)
    this.#requests.clear()
    this.#queue.length = 0
    this.#socket.close(cb)
    for (const job of jobs) job.cb(cancelled)
  }

  #learn(id: Buffer, peer: KRpcNode): void {
    if (this.#closed || id.equals(this.id)) return
    const old = this.nodes.get(id)
    if (old) {
      old.seen = Date.now()
      return
    }
    const contact = { id, host: peer.host, port: peer.port, seen: Date.now() }
    this.nodes.add(contact)
    if (this.nodes.get(id)) this.emit('node', contact)
  }

  response(peer: KRpcPeer, query: KRpcMessage, response: object, nodes?: KRpcNode[]): void {
    const r = {
      id: this.id,
      ...response,
      ...(nodes ? { nodes: encodeNodes(nodes, this.id.length) } : {}),
    }
    this.#send(peer, { t: query.t, y: 'r', r })
  }

  error(peer: KRpcPeer, query: KRpcMessage, e: [number, string]): void {
    this.#send(peer, { t: query.t, y: 'e', e })
  }

  #send(peer: KRpcPeer, packet: object): void {
    if (this.#closed) return
    this.#socket.send(bencode.encode(packet), peer.port, peer.address, (err) => {
      if (err && !this.#closed) this.emit('warning', err)
    })
  }

  #receive(data: Buffer, remote: RemoteInfo): void {
    if (this.#closed || !remote.port) return
    let message: KRpcMessage
    try {
      message = decodeMessage(data, this.id.length)
    } catch (error) {
      this.emit('warning', error instanceof Error ? error : new Error(String(error)))
      return
    }
    const peer = { host: remote.address, address: remote.address, port: remote.port }
    if (message.y === 'q') {
      if (this.#readOnly) return
      if (message.ro !== 1) this.#learn(message.a.id, peer)
      if (!this.#closed) this.emit('query', message, peer)
      return
    }
    if (message.t.length !== 4) return
    const id = message.t.readUInt32BE()
    const request = this.#requests.get(id)
    if (!request || request.address !== peer.address || request.node.port !== peer.port) return
    if (message.y === 'e') {
      const error = Object.assign(new Error(message.e.join(' ')), { code: message.e[0] })
      return this.#finish(id, error, message, peer)
    }
    if (request.node.id && !request.node.id.equals(message.r.id)) {
      return this.#finish(
        id,
        Object.assign(new Error('Unexpected node id'), { code: 'EUNEXPECTEDNODE' })
      )
    }
    this.#learn(message.r.id, peer)
    this.#finish(id, null, message, peer)
  }

  query(node: KRpcNode, query: KRpcQuery, cb: Reply): void {
    if (this.#closed) return queueMicrotask(() => cb(new Error('DHT is destroyed')))
    if (!node.host || !validPort(node.port))
      return queueMicrotask(() => cb(new Error('Invalid DHT endpoint')))
    this.#queue.push({ node, query, cb })
    this.#pump()
  }

  #pump(): void {
    while (!this.#closed && this.#requests.size < this.#limit && this.#queue.length) {
      const job = this.#queue.shift()!
      let t = randomBytes(4)
      while (this.#requests.has(t.readUInt32BE())) t = randomBytes(4)
      const id = t.readUInt32BE()
      const timer = setTimeout(() => {
        this.#finish(id, Object.assign(new Error('Query timed out'), { code: 'ETIMEDOUT' }))
      }, this.#timeout)
      const request: Request = { ...job, timer }
      this.#requests.set(id, request)
      const { node, query } = job
      const send = (err: Error | null, address: string): void => {
        if (this.#requests.get(id) !== request) return
        if (err) return this.#finish(id, err)
        request.address = address
        const a = { ...query.a, id: this.id, ...(node.token ? { token: node.token } : {}) }
        const packet = bencode.encode({
          t,
          y: 'q',
          q: query.q,
          a,
          ...(this.#readOnly ? { ro: 1 } : {}),
        })
        this.#socket.send(packet, node.port, address, (error) => {
          if (error && this.#requests.get(id) === request) this.#finish(id, error)
        })
      }
      if (isIPv4(node.host)) send(null, node.host)
      else lookup(node.host, 4, send)
    }
  }

  #finish(id: number, err: Error | null, message?: KRpcMessage, peer?: KRpcNode): void {
    const request = this.#requests.get(id)
    if (!request) return
    this.#requests.delete(id)
    clearTimeout(request.timer)
    request.cb(err, message, peer)
    this.#pump()
  }

  queryAll(nodes: KRpcNode[], query: KRpcQuery, visit: Visit | null, done: Done): void {
    let remaining = nodes.length
    if (!remaining) return done(new Error('No nodes to query'), 0)
    let hits = 0
    let failure = new Error('All queries failed')
    for (const node of nodes) {
      this.query(node, query, (err, message, peer) => {
        if (!err && message && peer) {
          hits++
          if (visit && !visit(message, peer)) visit = null
        } else if (err) {
          const code = Number((err as NodeJS.ErrnoException).code)
          if (code >= 300 && code < 400) failure = err
        }
        if (!--remaining) done(hits ? null : failure, hits)
      })
    }
  }

  populate(target: Buffer, query: KRpcQuery, done: () => void): void {
    this.closest(target, query, null, done)
  }

  closest(target: Buffer, query: KRpcQuery, visit: Visit | null, done: Done): void {
    const table = new RoutingTable(target, this.k)
    const initial = this.nodes.closest(target, this.k)
    for (const node of initial) table.add(node)
    const seeds = initial.length < this.#bootstrap.length ? [...this.#bootstrap] : []
    const queried = new Set<string>()
    const width = visit ? this.#limit : Math.min(this.#background, this.#limit)
    let pending = 0
    let hits = 0
    let stopped = false
    const step = (): void => {
      if (!stopped && !this.#closed) {
        const candidates: KRpcNode[] = [...seeds, ...table.closest(target, this.k)]
        for (const node of candidates) {
          if (pending >= width) break
          const key = node.host + ':' + node.port
          if (queried.has(key)) continue
          queried.add(key)
          pending++
          this.query(node, query, (err, message, peer) => {
            pending--
            if (err && node.id) {
              const code = (err as NodeJS.ErrnoException).code
              if (code === 'ETIMEDOUT' || code === 'EUNEXPECTEDNODE') {
                table.remove(node.id)
                this.nodes.remove(node.id)
              }
            }
            if (!err && message?.r && peer && !stopped && !this.#closed) {
              hits++
              queried.add(peer.host + ':' + peer.port)
              if (!message.r.id.equals(this.id)) table.add({ ...peer, id: message.r.id })
              if (message.r.nodes) {
                for (const other of decodeNodes(message.r.nodes, this.id.length)) {
                  if (!other.id.equals(this.id)) table.add(other)
                }
              }
              if (visit && !visit(message, peer)) stopped = true
            }
            step()
          })
        }
      }
      if (!pending)
        queueMicrotask(() => done(this.#closed ? new Error('DHT is destroyed') : null, hits))
    }
    step()
  }
}

export type KRpc = Pick<
  Rpc,
  | 'id'
  | 'nodes'
  | 'k'
  | 'on'
  | 'bind'
  | 'address'
  | 'destroy'
  | 'query'
  | 'queryAll'
  | 'response'
  | 'error'
  | 'populate'
  | 'closest'
>
