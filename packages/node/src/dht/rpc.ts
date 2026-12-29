import { randomBytes } from 'node:crypto'
import { createSocket, type RemoteInfo, type Socket } from 'node:dgram'
import { lookup } from 'node:dns'
import { EventEmitter } from 'node:events'
import { isIP, SocketAddress } from 'node:net'
import { networkInterfaces } from 'node:os'

import bencode from 'bencode'

import { addrToIPPort } from '@z-torrent/core/utils'

import { AddressVotes, validId } from './identity.js'
import { RoutingTable } from './routing-table.js'
import type { DHT, DHTOptions } from './client.js'
import {
  decodeMessage,
  encodePacket,
  decodePeer,
  encodePeer,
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

function normalizeHost(host: string): string {
  return host.replace(/^::ffff:(?=\d+\.)/i, '')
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
    const [host, port] = addrToIPPort(seed)
    return { host, port }
  })
}

export class Rpc extends EventEmitter<Events> {
  readonly id: Buffer
  readonly nodes: RoutingTable
  readonly #v4 = new AddressVotes()
  readonly #v6 = new AddressVotes()
  readonly k: number
  readonly #readOnly: boolean
  #socket?: Socket
  #family: 4 | 6 | 'dual'
  readonly #bindAddress: string | undefined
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
        if (dead.id) this.nodes.remove(dead.id, dead.host)
        this.#learn(candidate.id, candidate)
      })
    })
    this.#bindAddress = opts.bindAddress
    if (opts.family !== undefined && ![4, 6, 'dual'].includes(opts.family))
      throw new Error('Invalid DHT address family')
    const dual =
      !opts.socket &&
      Object.values(networkInterfaces()).some((entries) =>
        entries?.some((entry) => entry.family === 'IPv6')
      )
    this.#family = opts.family ?? (dual ? 'dual' : 4)
    if (this.#bindAddress && !this.supports(this.#bindAddress))
      throw new Error('DHT bind address does not match family')
    if (opts.socket) this.#attach(opts.socket)
  }

  supports(host: string): boolean {
    const family = isIP(normalizeHost(host))
    return this.#family === 'dual' || !family || family === this.#family
  }

  #transport(): Socket {
    if (!this.#socket)
      this.#attach(
        createSocket({ type: this.#family === 4 ? 'udp4' : 'udp6', ipv6Only: this.#family === 6 })
      )
    return this.#socket!
  }

  #attach(socket: Socket): void {
    this.#socket = socket
    socket.on('listening', () => {
      if (this.#closed) return
      this.nodes.rebind(normalizeHost(socket.address().address))
      this.emit('listening')
    })
    socket.on('error', (err: NodeJS.ErrnoException) => {
      this.emit(err.code === 'EADDRINUSE' || err.code === 'EACCES' ? 'error' : 'warning', err)
    })
    socket.on('message', (data, remote) => this.#receive(data, remote))
  }

  bind(...args: Parameters<DHT['listen']>): void {
    const [port, address, cb] = args
    const host = typeof address === 'string' ? address : this.#bindAddress
    if (host && !this.supports(host)) throw new Error('DHT bind address does not match family')
    if (host && !this.#socket && this.#family === 'dual' && host !== '::') {
      this.#family = isIP(host) === 6 ? 6 : 4
    }
    const callback =
      typeof port === 'function' ? port : typeof address === 'function' ? address : cb
    this.#transport().bind(typeof port === 'number' ? port : 0, host, callback)
  }

  address(): ReturnType<Socket['address']> {
    if (!this.#socket) throw new Error('DHT is not listening')
    return this.#socket.address()
  }

  destroy(cb: () => void): void {
    this.#closed = true
    const cancelled = new Error('DHT query cancelled')
    const jobs = [...this.#requests.values(), ...this.#queue]
    for (const request of this.#requests.values()) clearTimeout(request.timer)
    this.#requests.clear()
    this.#queue.length = 0
    if (this.#socket) this.#socket.close(cb)
    else queueMicrotask(cb)
    for (const job of jobs) job.cb(cancelled)
  }

  idFor(host: string): Buffer {
    return this.nodes.idFor(normalizeHost(host))
  }

  #observe(source: string, compact?: Buffer): void {
    if (!compact || this.id.length !== 20) return
    const reported = decodePeer(compact)
    const votes = source.includes(':') ? this.#v6 : this.#v4
    if (reported && votes.record(source, reported.host)) this.nodes.rebind(reported.host)
  }

  #learn(id: Buffer, peer: KRpcNode): void {
    if (this.#closed || id.equals(this.idFor(peer.host))) return
    const old = this.nodes.get(id, peer.host)
    if (old) {
      if (old.host === peer.host) {
        old.seen = Date.now()
        return
      }
      if (validId(old.id, old.host) || !validId(id, peer.host)) return
    }
    const contact = { id, host: peer.host, port: peer.port, seen: Date.now() }
    this.nodes.add(contact)
    if (this.nodes.get(id, peer.host)) this.emit('node', contact)
  }

  response(peer: KRpcPeer, query: KRpcMessage, response: object, nodes?: KRpcNode[]): void {
    const r: { id: Buffer; nodes?: Buffer; nodes6?: Buffer; values?: Buffer[] } = {
      ...response,
      id: this.idFor(peer.address),
    }
    if (nodes) {
      nodes = nodes.filter((node) => node.id && validId(node.id, node.host))
      const want = query.a?.want ?? [isIP(peer.address) === 6 ? 'n6' : 'n4']
      if (want.includes('n4') && this.#family !== 6) r.nodes = encodeNodes(nodes, this.id.length, 4)
      if (want.includes('n6') && this.#family !== 4)
        r.nodes6 = encodeNodes(nodes, this.id.length, 6)
    }
    const packet = {
      t: query.t,
      ...(query.c && { c: query.c }),
      y: 'r',
      ip: encodePeer(peer.address, peer.port),
      r,
    }
    if (r.values?.length) {
      const size = r.values[0]!.length
      const available = 1024 - bencode.encode({ ...packet, r: { ...r, values: [] } }).length
      r.values = r.values.slice(0, Math.max(0, Math.floor(available / (size === 6 ? 8 : 21))))
    }
    this.#send(peer, packet, query.q === 'get')
  }

  error(peer: KRpcPeer, query: KRpcMessage, e: [number, string]): void {
    this.#send(peer, {
      t: query.t,
      ...(query.c && { c: query.c }),
      y: 'e',
      ip: encodePeer(peer.address, peer.port),
      e,
    })
  }

  #destination(host: string): string {
    return this.#family === 'dual' && isIP(host) === 4 ? '::ffff:' + host : host
  }

  #send(peer: KRpcPeer, packet: object, valueReply = false): void {
    if (this.#closed) return
    const data = encodePacket(packet)
    // BEP 44 values have a separate 1000-byte limit before the signature and envelope.
    if (data.length > 1024 && !valueReply) return
    this.#transport().send(data, peer.port, this.#destination(peer.address), (err) => {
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
    const address = normalizeHost(remote.address)
    const peer = { host: address, address, port: remote.port }
    if (message.y === 'q') {
      if (this.#readOnly) return
      if (!message.c && message.ro !== 1 && validId(message.a.id, address))
        this.#learn(message.a.id, peer)
      if (!this.#closed) this.emit('query', message, peer)
      return
    }
    if (message.t.length !== 4) return
    const id = message.t.readUInt32BE()
    const request = this.#requests.get(id)
    if (!request || request.address !== peer.address || request.node.port !== peer.port) return
    const channel = request.query.c
    if (channel ? !message.c?.equals(channel) : message.c) return
    if (message.y === 'e') {
      if (!channel) this.#observe(address, message.ip)
      const error = Object.assign(new Error(message.e.join(' ')), { code: message.e[0] })
      return this.#finish(id, error, message, peer)
    }
    if (request.node.id && !request.node.id.equals(message.r.id)) {
      return this.#finish(
        id,
        Object.assign(new Error('Unexpected node id'), { code: 'EUNEXPECTEDNODE' })
      )
    }
    if (!channel) {
      this.#observe(address, message.ip)
      this.#learn(message.r.id, peer)
    }
    this.#finish(id, null, message, peer)
  }

  query(node: KRpcNode, query: KRpcQuery, cb: Reply): void {
    if (this.#closed) return queueMicrotask(() => cb(new Error('DHT is destroyed')))
    if (this.#bindAddress && !this.#socket) this.bind()
    if (node.host && normalizeHost(node.host) !== node.host)
      node = { ...node, host: normalizeHost(node.host) }
    if (!node.host || !validPort(node.port) || !this.supports(node.host))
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
        const a = {
          ...query.a,
          id: this.idFor(address),
          ...(node.token ? { token: node.token } : {}),
        }
        const packet = encodePacket({
          t,
          y: 'q',
          q: query.q,
          ...(query.c && { c: query.c }),
          a,
          ...(this.#readOnly ? { ro: 1 } : {}),
        })
        this.#transport().send(packet, node.port, this.#destination(address), (error) => {
          if (error && this.#requests.get(id) === request) this.#finish(id, error)
        })
      }
      if (isIP(node.host) === 6)
        send(null, new SocketAddress({ address: node.host, family: 'ipv6' }).address)
      else if (isIP(node.host) === 4) send(null, node.host)
      else lookup(node.host, node.family ?? (this.#family === 'dual' ? 0 : this.#family), send)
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
    if (this.#family === 'dual') query = { ...query, a: { ...query.a, want: ['n4', 'n6'] } }
    this.closest(target, query, null, done)
  }

  closest(target: Buffer, query: KRpcQuery, visit: Visit | null, done: Done): void {
    if (this.#bindAddress && !this.#socket && !this.#closed) this.bind()
    const table = new RoutingTable(target, this.k)
    const initial = this.nodes.closest(target, this.k).filter((node) => this.supports(node.host))
    for (const node of initial) table.add(node)
    const seeds: KRpcNode[] = []
    for (const family of [4, 6] as const) {
      if (this.#family !== 'dual' && family !== this.#family) continue
      const candidates = this.#bootstrap.filter(
        (node) => !isIP(node.host) || isIP(node.host) === family
      )
      if (initial.filter((node) => isIP(node.host) === family).length < candidates.length) {
        for (const node of candidates) seeds.push(isIP(node.host) ? node : { ...node, family })
      }
    }
    if (
      this.#family === 'dual' &&
      query.q === 'get_peers' &&
      (!initial.some((node) => isIP(node.host) === 4) ||
        !initial.some((node) => isIP(node.host) === 6))
    ) {
      query = { ...query, a: { ...query.a, want: ['n4', 'n6'] } }
    }
    const queried = new Set<string>()
    const width =
      visit && !(query.q === 'get_peers' && 'scrape' in (query.a ?? {}))
        ? this.#limit
        : Math.min(this.#background, this.#limit)
    let pending = 0
    let hits = 0
    let stopped = false
    const step = (): void => {
      if (!stopped && !this.#closed) {
        const candidates: KRpcNode[] = [...seeds, ...table.closest(target, this.k)]
        for (const node of candidates) {
          if (pending >= width) break
          const key = (node.family ?? '') + '/' + node.host + ':' + node.port
          if (queried.has(key)) continue
          queried.add(key)
          pending++
          this.query(node, query, (err, message, peer) => {
            pending--
            if (err && node.id) {
              const code = (err as NodeJS.ErrnoException).code
              if (code === 'ETIMEDOUT' || code === 'EUNEXPECTEDNODE') {
                table.remove(node.id, node.host)
                this.nodes.remove(node.id, node.host)
              }
            }
            if (!err && message?.r && peer && !stopped && !this.#closed) {
              if (validId(message.r.id, peer.host)) hits++
              queried.add('/' + peer.host + ':' + peer.port)
              if (!message.r.id.equals(this.idFor(peer.host)))
                table.add({ ...peer, id: message.r.id })
              for (const family of [4, 6] as const) {
                const contacts = family === 4 ? message.r.nodes : message.r.nodes6
                if (!contacts || (this.#family !== 'dual' && this.#family !== family)) continue
                for (const other of decodeNodes(contacts, this.id.length, family)) {
                  if (!other.id.equals(this.idFor(other.host))) table.add(other)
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
> & {
  readonly nodes: Pick<RoutingTable, 'metadata' | 'get' | 'closest' | 'toArray'> & {
    add(node: KRpcNode & { id: Buffer }): void
    remove(id: Buffer, host?: string): void
  }
} & Partial<Pick<Rpc, 'supports' | 'idFor'>>
