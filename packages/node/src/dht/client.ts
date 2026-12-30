import { EventEmitter } from 'eventemitter3'
import Debug from 'debug'
import { LRUCache } from 'lru-cache'
import { sha1 as sha1Noble } from '@noble/hashes/sha1'
import { randomBytes } from 'uint8-util'

import { Topic, type TopicListener } from './topic.js'
import { verifyItem } from './publication.js'
import { validId } from './identity.js'
import { SampleRequests, type DhtSample } from './sample.js'
import { ScrapeFilters, type DhtScrape } from './scrape.js'
import { PeerCache } from './peer-cache.js'
import { RoutingTable } from './routing-table.js'
import { Rpc, type KRpc } from './rpc.js'
import {
  encodeSigData,
  encodeValue,
  decodeValue,
  encodePeer,
  decodePeer,
  toBuffer,
  type DhtValue,
  type KRpcNode,
  type KRpcMessage,
  type KRpcQuery,
  type KRpcPeer,
} from './codec.js'

const debug = Debug('@z-torrent/node:dht:client')

const ROTATE_INTERVAL = 5 * 60 * 1000 // rotate secrets every 5 minutes
const BUCKET_OUTDATED_TIMESPAN = 15 * 60 * 1000 // check nodes in bucket in 15 minutes old buckets

interface PingOptions {
  older: KRpcNode[]
  swap: (node: KRpcNode) => void
}

interface SerializedValue {
  v: string
  id: string
  seq?: number
  sig?: string
  k?: string
}

interface TableValue {
  v: DhtValue
  id: Buffer
  seq?: number
  sig?: Buffer
  k?: Buffer
  salt?: Buffer
}

interface PutOpts {
  topic?: boolean
  v: DhtValue | string
  k?: Buffer
  seq?: number
  sign?: (data: Buffer) => Buffer
  sig?: Buffer
  salt?: Buffer
  cas?: number
}

interface GetOpts {
  verify?: (sig: Buffer, data: Buffer, key: Buffer) => boolean
  salt?: Buffer
  cache?: boolean
}

interface GetValueResponse {
  v: DhtValue
  id?: Buffer
  token?: Buffer
  k?: Buffer
  sig?: Buffer
  seq?: number
  salt?: Buffer
}

export class DHT extends EventEmitter {
  #tables: LRUCache<string, RoutingTable>
  #values: LRUCache<string, TableValue>
  #peers: PeerCache
  /** Optional policy for accepting and forwarding signed torrent updates. */
  allowTopicUpdate?: (target: string, hash: string, seq: number) => boolean
  readonly #topics = new Map<string, Topic>()
  readonly #samples = new SampleRequests()
  #secrets: [Buffer, Buffer] | null
  #hash: (buf: Buffer) => Buffer
  #hashLength: number
  #rpc: KRpc
  #verify: ((sig: Buffer, data: Buffer, key: Buffer) => boolean) | null
  #host: string | false | null
  #interval: ReturnType<typeof setInterval>
  #runningBucketCheck: boolean
  #bucketCheckTimeout: ReturnType<typeof setTimeout> | null
  #bucketOutdatedTimeSpan: number

  listening: boolean
  destroyed: boolean
  nodeId: Buffer
  nodes: KRpc['nodes']
  readonly readOnly: boolean
  ready: boolean

  constructor(opts: DHTOptions = {}) {
    super()

    this.readOnly = opts.readOnly === true
    if (this.readOnly && opts.krpc) throw new Error('BEP 43 requires the built-in RPC transport')
    const onlistening = (): void => {
      this.listening = true
      this.#debug('listening %d', this.address().port)
      this.updateBucketTimestamp()
      this.#setBucketCheckInterval()
      this.emit('listening')
    }
    const onquery = (query: KRpcMessage, peer: KRpcPeer): void => {
      this.#onquery(query, peer)
    }
    const rotateSecrets = (): void => {
      this.#rotateSecrets()
    }
    const bootstrap = (): void => {
      if (!this.destroyed) this.#bootstrap(opts.bootstrap !== false)
    }
    const onwarning = (err: Error): void => {
      this.emit('warning', err)
    }
    const onerror = (err: Error): void => {
      this.emit('error', err)
    }
    const onnode = (node: KRpcNode): void => {
      this.emit('node', node)
    }

    this.#tables = new LRUCache<string, RoutingTable>({
      max: opts.maxTables || 1000,
      ttl: ROTATE_INTERVAL,
      ttlAutopurge: true,
    })
    this.#values = new LRUCache<string, TableValue>({
      max: opts.maxValues || 1000,
    })
    this.#peers = new PeerCache(opts.maxPeers || 10000, opts.maxAge || 0)

    this.#secrets = null
    this.#hash = opts.hash || sha1
    this.#hashLength = this.#hash(Buffer.from('')).length
    this.#rpc = opts.krpc ?? new Rpc(opts, this.#hashLength)
    this.#rpc.on('query', onquery)
    this.#rpc.on('node', onnode)
    this.#rpc.on('warning', onwarning)
    this.#rpc.on('error', onerror)
    this.#rpc.on('listening', onlistening)
    this.#rotateSecrets()
    this.#verify = opts.verify || null
    this.#host = opts.host ?? null
    this.#interval = setInterval(rotateSecrets, ROTATE_INTERVAL)
    this.#runningBucketCheck = false
    this.#bucketCheckTimeout = null
    this.#bucketOutdatedTimeSpan = opts.timeBucketOutdated || BUCKET_OUTDATED_TIMESPAN

    this.listening = false
    this.destroyed = false
    this.nodeId = this.#rpc.id
    this.nodes = this.#rpc.nodes
    this.ready = false

    // A replacement may trigger another ping. Only the newest pending candidate matters.
    let checking = false
    let pending: PingOptions | undefined
    const ping = (older: KRpcNode[], swap: PingOptions['swap']): void => {
      if (this.destroyed) return
      if (checking) {
        pending = { older, swap }
        return
      }
      checking = true
      this.#debug('received ping', older)
      this.#checkNodes(older, false, (_, deadNode) => {
        if (this.destroyed) return
        if (deadNode) swap(deadNode)
        checking = false
        if (pending) {
          const next = pending
          pending = undefined
          ping(next.older, next.swap)
        }
      })
    }
    this.#rpc.on('ping', ping)

    queueMicrotask(bootstrap as () => void)

    this.#debug('new DHT %s', this.nodeId)
  }

  #setBucketCheckInterval() {
    const checkBucket = (): void => {
      const diff = Date.now() - this.#rpc.nodes.metadata.lastChange

      if (diff < this.#bucketOutdatedTimeSpan) return queueNext()

      this.#pingAll(() => {
        if (this.destroyed) return

        if (this.nodes.toArray().length < 1) {
          // node is currently isolated,
          // retry with initial bootstrap nodes
          this.#bootstrap(true)
        }

        queueNext()
      })
    }
    const queueNext = (): void => {
      if (!this.#runningBucketCheck || this.destroyed) return
      const nextTimeout = Math.floor(Math.random() * interval + interval / 2)
      this.#bucketCheckTimeout = setTimeout(checkBucket, nextTimeout)
    }

    const interval = 1 * 60 * 1000 // check age of bucket every minute

    this.#runningBucketCheck = true
    queueNext()
  }

  #pingAll(cb: () => void) {
    this.#checkAndRemoveNodes(this.nodes.toArray(), cb)
  }

  removeBucketCheckInterval() {
    this.#runningBucketCheck = false
    clearTimeout(this.#bucketCheckTimeout!)
  }

  updateBucketTimestamp() {
    this.#rpc.nodes.metadata.lastChange = Date.now()
  }

  #checkAndRemoveNodes(nodes: KRpcNode[], cb: (err: Error | null, node?: KRpcNode | null) => void) {
    this.#checkNodes(nodes, true, (_, node) => {
      if (node && node.id) this.#rpc.nodes.remove(node.id, node.host)
      cb(null, node)
    })
  }

  #checkNodes(nodes: KRpcNode[], force: boolean, cb: (err: null, node?: KRpcNode | null) => void) {
    const test = (acc: KRpcNode[]): void => {
      let current: KRpcNode | null = null

      while (acc.length) {
        current = acc.pop()!
        if (!current.id || force) break
        if (Date.now() - (current.seen || 0) > 10000) break // not pinged within 10s
        current = null
      }

      if (!current) return cb(null)

      this.#sendPing(current, (err) => {
        if (!err) {
          this.updateBucketTimestamp()
          return test(acc)
        }
        cb(null, current)
      })
    }

    test([...nodes])
  }

  addNode(node: DHTNode) {
    if (node.id) {
      node.id = toBuffer(node.id)
      const old = !!this.#rpc.nodes.get(node.id, node.host)
      this.#rpc.nodes.add({ ...node, id: node.id })
      if (!old) {
        this.emit('node', node)
        this.updateBucketTimestamp()
      }
      return
    }
    this.#sendPing(node as KRpcNode, (_, node) => {
      if (node) this.addNode(node)
    })
  }

  removeNode(id: Buffer | string) {
    this.#rpc.nodes.remove(toBuffer(id))
  }

  #sendPing(node: KRpcNode, cb: (err: Error | null, node?: KRpcNode) => void) {
    const expectedId = node.id
    this.#rpc.query(
      node,
      { q: 'ping' },
      (err: Error | null, pong?: KRpcMessage, node?: KRpcNode) => {
        if (err) return cb(err)
        if (
          !pong ||
          !pong.r ||
          !pong.r.id ||
          !Buffer.isBuffer(pong.r.id) ||
          pong.r.id.length !== this.#hashLength
        ) {
          return cb(new Error('Bad reply'))
        }
        if (Buffer.isBuffer(expectedId) && !expectedId.equals(pong.r.id)) {
          return cb(new Error('Unexpected node id'))
        }

        this.updateBucketTimestamp()
        cb(null, {
          id: pong.r.id,
          host: (node?.host || node?.address)!,
          port: node!.port,
        })
      }
    )
  }

  toJSON(): {
    nodes: Array<{ host: string; port: number }>
    values: Record<string, SerializedValue>
  } {
    const values: Record<string, SerializedValue> = {}
    this.#values.forEach((value, key) => {
      values[key] = {
        v: (Buffer.isBuffer(value.v) ? value.v : encodeValue(value.v)).toString('hex'),
        id: value.id.toString('hex'),
      }
      if (value.seq != null) values[key].seq = value.seq
      if (value.sig != null) values[key].sig = value.sig.toString('hex')
      if (value.k != null) values[key].k = value.k.toString('hex')
    })
    return {
      nodes: this.#rpc.nodes.toArray().map(toNode),
      values,
    }
  }

  put(
    opts: PutOpts | Buffer | string,
    cb?: (err: Error | null, key?: Buffer, n?: number) => void
  ): Buffer {
    if (this.readOnly) throw new Error('Cannot put on a read-only DHT')
    if (Buffer.isBuffer(opts) || typeof opts === 'string') opts = { v: opts }
    const isMutable = !!(opts as PutOpts).k
    if ((opts as PutOpts).v === undefined) {
      throw new Error('opts.v not given')
    }
    const { v } = opts
    if (typeof v !== 'string' && !Buffer.isBuffer(v)) {
      if (!isMutable) throw new Error('Structured values require a signed BEP 44 publication')
      if ('encoded' in v && Buffer.isBuffer(v.encoded))
        opts = { ...opts, v: decodeValue(Buffer.from(v.encoded)) }
      else if (
        !('ih' in v) ||
        !Buffer.isBuffer(v.ih) ||
        (v.ih.length !== 20 && v.ih.length !== 32) ||
        Object.keys(v).length !== 1
      )
        throw new Error('Invalid BEP 46 value')
    } else if (v.length >= 1000) {
      throw new Error('v must be less than 1000 bytes in put()')
    }
    if (
      isMutable &&
      (opts as PutOpts).cas !== undefined &&
      typeof (opts as PutOpts).cas !== 'number'
    ) {
      throw new Error('opts.cas must be an integer if provided')
    }
    if (isMutable && (opts as PutOpts).k!.length !== 32) {
      throw new Error('opts.k ed25519 public key must be 32 bytes')
    }
    if (
      isMutable &&
      typeof (opts as PutOpts).sign !== 'function' &&
      !Buffer.isBuffer((opts as PutOpts).sig)
    ) {
      throw new Error('opts.sign function or options.sig signature is required for mutable put')
    }
    if (isMutable && (opts as PutOpts).salt && (opts as PutOpts).salt!.length > 64) {
      throw new Error('opts.salt is > 64 bytes long')
    }
    if (isMutable && (opts as PutOpts).seq === undefined) {
      throw new Error('opts.seq not provided for a mutable update')
    }
    if (isMutable && typeof (opts as PutOpts).seq !== 'number') {
      throw new Error('opts.seq not an integer')
    }

    if (
      opts.topic &&
      (!isMutable || encodeValue(typeof v === 'string' ? Buffer.from(v) : v).length > 1000)
    )
      throw new Error('Topics require a signed value up to 1000 bytes')
    return this.#put(opts as PutOpts, cb || noop)
  }

  #put(opts: PutOpts, cb: (err: Error | null, key?: Buffer, n?: number) => void): Buffer {
    const isMutable = !!opts.k
    const v = typeof opts.v === 'string' ? Buffer.from(opts.v) : opts.v
    const key = isMutable
      ? this.#hash(opts.salt ? Buffer.concat([opts.k!, opts.salt]) : opts.k!)
      : this.#hash(encodeValue(v))

    const table = this.#tables.get(key.toString('hex'))
    if (!table) return this.#preput(key, opts, cb)

    const message: { q: 'put'; a: TableValue & { token: Buffer | null; cas?: number } } = {
      q: 'put',
      a: {
        id: this.#rpc.id,
        token: null as Buffer | null, // queryAll sets this
        v,
      },
    }

    if (isMutable) {
      if (typeof opts.cas === 'number') message.a.cas = opts.cas
      if (opts.salt) message.a.salt = opts.salt
      if (opts.k) message.a.k = opts.k
      if (opts.seq !== undefined) message.a.seq = opts.seq
      if (typeof opts.sign === 'function') message.a.sig = opts.sign(encodeSigData(message.a))
      else if (Buffer.isBuffer(opts.sig)) message.a.sig = opts.sig
    } else {
      this.#values.set(key.toString('hex'), message.a)
    }

    this.#rpc.queryAll(table.closest(key), message, null, (err, n) => {
      if (err) return cb(err, key, n)
      if (n && opts.topic && message.a.k && !this.destroyed) {
        const topic = this.#topic(message.a.k, message.a.salt ?? Buffer.alloc(0))
        if (topic) {
          topic.accept(message.a)
          clearTimeout(topic.publication)
          topic.publication = setTimeout(() => {
            delete topic.publication
            this.#leave(topic)
          }, 30_000).unref()
        }
      }
      cb(null, key, n)
    })

    return key
  }

  #topic(key: Buffer, salt: Buffer): Topic | undefined {
    const target = sha1(Buffer.concat([key, salt]))
    const id = target.toString('hex')
    let topic = this.#topics.get(id)
    if (!topic && this.#topics.size < 256) {
      topic = new Topic(
        this.#rpc,
        target,
        Buffer.from(key),
        Buffer.from(salt),
        (hash, seq) => this.allowTopicUpdate?.(id, hash, seq) ?? true
      )
      this.#topics.set(id, topic)
    }
    return topic
  }

  #leave(topic: Topic): void {
    if (topic.listeners.size || topic.publication) return
    topic.close()
    this.#topics.delete(topic.target.toString('hex'))
  }

  /** Join the BEP 50 overlay for a BEP 46 key and salt. */
  subscribeTopic(
    key: Buffer,
    salt: Buffer,
    listener: (hash: string, seq: number) => void
  ): () => void {
    return this.#listen(key, salt, ({ v, seq }) => {
      if ('ih' in v) listener(v.ih.toString('hex'), seq)
    })
  }

  /** Receive exact bencoded BEP 44 values, starting with a mainline lookup. */
  subscribeItem(
    key: Buffer,
    salt: Buffer,
    listener: (value: Buffer, seq: number, sig: Buffer) => void
  ): () => void {
    const stop = this.#listen(key, salt, ({ v, seq, sig }) =>
      listener(Buffer.from(encodeValue(v)), seq, Buffer.from(sig))
    )
    const target = sha1(Buffer.concat([key, salt]))
    this.get(
      target,
      { cache: false, verify: verifyItem, ...(salt.length && { salt: Buffer.from(salt) }) },
      (err) => {
        if (err && !this.destroyed) this.emit('warning', err)
      }
    )
    return stop
  }

  #listen(key: Buffer, salt: Buffer, listener: TopicListener): () => void {
    if (this.readOnly || this.destroyed || key.length !== 32 || salt.length > 64)
      throw new Error('BEP 50 requires a writable DHT and valid key and salt')
    const topic = this.#topic(key, salt)
    if (!topic) throw new Error('BEP 50 topic limit reached')
    topic.listen(listener)
    return () => {
      if (topic.listeners.delete(listener)) this.#leave(topic)
    }
  }

  #preput(
    key: Buffer,
    opts: PutOpts,
    cb: (err: Error | null, key?: Buffer, n?: number) => void
  ): Buffer {
    this.#closest(
      key,
      {
        q: 'get',
        a: {
          id: this.#rpc.id,
          target: key,
        },
      },
      null,
      (err, _n?) => {
        if (err) return cb(err)
        this.put(opts, cb)
      }
    )

    return key
  }

  get(
    key: Buffer | string,
    opts?: GetOpts | ((err: Error | null, value: GetValueResponse | null) => void),
    cb?: (err: Error | null, value: GetValueResponse | null) => void
  ): void {
    const keyBuf = toBuffer(key)
    if (typeof opts === 'function') {
      cb = opts
      opts = undefined
    }

    if (!opts) opts = {}
    const verify = (opts as GetOpts).verify || this.#verify
    const hash = this.#hash
    const topic = this.#topics.get(keyBuf.toString('hex'))
    let value: GetValueResponse | null = this.#values.get(keyBuf.toString('hex')) || null

    if (value && (opts as GetOpts).cache !== false) {
      const tableVal: TableValue = {
        v: value.v,
        id: value.id || this.#rpc.id,
        ...(value.seq !== undefined ? { seq: value.seq } : {}),
        ...(value.sig ? { sig: value.sig } : {}),
        ...(value.k ? { k: value.k } : {}),
        ...(value.salt ? { salt: value.salt } : {}),
      }
      value = createGetResponse(this.#rpc.id, null, tableVal)
      return queueMicrotask(() => done(null))
    }

    this.#closest(
      keyBuf,
      {
        q: 'get',
        a: {
          id: this.#rpc.id,
          target: keyBuf,
        },
      },
      onreply,
      done
    )

    function done(err: Error | null) {
      if (err) return cb!(err, null)
      if (value) topic?.accept(value)
      cb!(null, value)
    }

    function onreply(message: KRpcMessage): boolean {
      if (!message.r?.v) return true
      const r: GetValueResponse = { ...message.r, v: message.r.v }

      const isMutable = r.k || r.sig

      if ((opts as GetOpts).salt) r.salt = Buffer.from((opts as GetOpts).salt!)

      if (isMutable) {
        const validate = verify ?? verifyItem
        if (!r.sig || !r.k || typeof r.seq !== 'number' || r.seq < 0 || (r.salt?.length ?? 0) > 64)
          return true
        if (!validate(r.sig, encodeSigData(r), r.k)) return true
        if (
          hash(r.salt ? Buffer.concat([r.k as Buffer, r.salt as Buffer]) : (r.k as Buffer)).equals(
            keyBuf as Uint8Array
          )
        ) {
          if (!value || r.seq > (value?.seq ?? -1)) value = r
        }
      } else {
        if (hash(encodeValue(r.v)).equals(keyBuf as Uint8Array)) {
          value = r
          return false
        }
      }

      return true
    }
  }

  announce(
    infoHash: Buffer | string,
    port: number | (() => void),
    cb?: (err?: Error | null) => void,
    { seed = false }: { seed?: boolean } = {}
  ): void {
    if (typeof port === 'function') return this.announce(infoHash, 0, port, { seed })
    if (this.readOnly) {
      this.lookup(infoHash, cb, { noseed: seed })
      return
    }
    infoHash = normalizeDhtInfoHash(toBuffer(infoHash))
    if (!cb) cb = noop

    const table = this.#tables.get(infoHash.toString('hex'))
    if (!table) return this.#preannounce(infoHash, port, cb, seed)

    if (this.#host) {
      const dhtPort = this.listening ? this.address().port : 0
      this.#addPeer(
        { host: this.#host, port: port || dhtPort },
        infoHash,
        {
          host: this.#host,
          port: dhtPort,
        },
        seed
      )
    }

    const message = {
      q: 'announce_peer',
      a: {
        id: this.#rpc.id,
        token: null as Buffer | null, // queryAll sets this
        info_hash: infoHash,
        port,
        implied_port: port ? 0 : 1,
        ...(seed ? { seed: 1 } : {}),
      },
    }

    this.#debug('announce %s %d', infoHash, port)
    this.#rpc.queryAll(table.closest(infoHash), message, null, cb)
  }

  #preannounce(
    infoHash: Buffer,
    port: number,
    cb: (err?: Error | null) => void,
    seed: boolean
  ): void {
    this.lookup(
      infoHash,
      (err) => {
        if (this.destroyed) return cb(new Error('dht is destroyed'))
        if (err) return cb(err)
        this.announce(infoHash, port, cb, { seed })
      },
      { noseed: seed }
    )
  }

  /** Drop cached get_peers routing state for this info hash (e.g. when removing a torrent). */
  removeTorrentRoutingTable(infoHash: Buffer | Uint8Array | string): void {
    this.#tables.delete(normalizeDhtInfoHash(toBuffer(infoHash)).toString('hex'))
  }

  /** Query one BEP 51 endpoint without starting an iterative lookup. */
  async sampleInfohashes(addr: string, target?: string): Promise<DhtSample | null> {
    if (this.destroyed) throw new Error('DHT is destroyed')
    return this.#samples.query(this.#rpc, addr, target)
  }

  /** BEP 33 estimates without announcing or emitting peer events. */
  async scrape(infoHash: Buffer | string): Promise<DhtScrape | null> {
    if (this.destroyed) throw new Error('DHT is destroyed')
    if (typeof infoHash === 'string' && !/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(infoHash))
      throw new Error('Invalid DHT info hash')
    const target = normalizeDhtInfoHash(toBuffer(infoHash))
    if (target.length !== this.#hashLength) throw new Error('Invalid DHT target length')
    const filters = new ScrapeFilters()
    return new Promise((resolve, reject) => {
      this.#rpc.closest(
        target,
        {
          q: 'get_peers',
          a: { id: this.#rpc.id, info_hash: target, scrape: 1 },
        },
        ({ r }) => {
          filters.merge(r?.BFsd, r?.BFpe)
          return true
        },
        (err) => (err ? reject(err) : resolve(filters.result()))
      )
    })
  }

  lookup(
    infoHash: Buffer | string,
    cb?: (err?: Error | null) => void,
    { noseed = false }: { noseed?: boolean } = {}
  ): () => void {
    const emit = (values?: Buffer[], from?: KRpcNode): void => {
      if (!values) values = this.#peers.get(infoHash!.toString('hex'), undefined, noseed)
      const peers = decodePeers(values)
      for (let i = 0; i < peers.length; i++) {
        this.emit('peer', peers[i], infoHash, from || null)
      }
    }

    infoHash = normalizeDhtInfoHash(toBuffer(infoHash))
    if (!cb) cb = noop

    let aborted = false

    this.#debug('lookup %s', infoHash)
    queueMicrotask(emit)
    this.#closest(
      infoHash,
      {
        q: 'get_peers',
        a: {
          id: this.#rpc.id,
          ...(noseed ? { noseed: 1 } : {}),
          info_hash: infoHash,
        },
      },
      onreply,
      cb
    )

    function onreply(message: KRpcMessage, node: KRpcNode): boolean {
      if (aborted) return false
      if (message.r && message.r.values) emit(message.r.values, node)
      return true
    }

    return function abort() {
      aborted = true
    }
  }

  /** BEP 42 node ID currently sent to an IPv4 or IPv6 destination. */
  nodeIdFor(host: string): Buffer {
    return Buffer.from(this.#rpc.idFor?.(host) ?? this.nodeId)
  }

  /** Whether a connection can exchange BEP 5 PORT messages with this DHT. */
  supports(host: string): boolean {
    return this.#rpc.supports?.(host) ?? true
  }

  address(): { port: number; address: string; family: string } {
    return this.#rpc.address()
  }

  // listen([port], [address], [onlistening])
  listen(
    ...args:
      | []
      | [callback: () => void]
      | [port: number | undefined, callback?: () => void]
      | [port: number, address: string, callback?: () => void]
  ): void {
    this.#rpc.bind(...args)
  }

  destroy(cb?: () => void) {
    if (this.destroyed) {
      if (cb) queueMicrotask(cb)
      return
    }
    this.destroyed = true

    for (const topic of this.#topics.values()) topic.close()
    this.#topics.clear()
    clearInterval(this.#interval)
    this.removeBucketCheckInterval()
    this.#peers.clear()
    this.#samples.clear()
    this.#debug('destroying')
    this.#rpc.destroy(() => {
      this.emit('close')
      if (cb) cb()
    })
  }

  #onquery(query: KRpcMessage, peer: KRpcPeer) {
    if (query.c) return this.#topics.get(query.c.toString('hex'))?.reply(query, peer)
    if (query.q === undefined || query.q === null) return

    const q = query.q.toString()
    this.#debug('received %s query from %s:%d', q, peer.address, peer.port)
    if (!query.a) return

    switch (q) {
      case 'ping':
        return this.#rpc.response(peer, query, { id: this.#rpc.id })

      case 'find_node':
        return this.#onfindnode(query, peer)

      case 'sample_infohashes': {
        const target = query.a.target
        if (target?.length !== 20 || this.#hashLength !== 20)
          return this.#rpc.error(peer, query, [203, 'Invalid sample_infohashes target'])
        // Leave room for 24 hashes and both address families in a 1024-byte reply.
        const nodes = this.#rpc.nodes.closest(target, Math.min(this.#rpc.k, 4))
        return this.#rpc.response(peer, query, { id: this.#rpc.id, ...this.#peers.sample() }, nodes)
      }

      case 'get_peers':
        return this.#ongetpeers(query, peer)

      case 'announce_peer':
        return this.#onannouncepeer(query, peer)

      case 'get':
        return this.#onget(query, peer)

      case 'put':
        return this.#onput(query, peer)
    }
  }

  #onfindnode(query: KRpcMessage, peer: KRpcPeer) {
    const target = query.a!.target
    if (!target)
      return this.#rpc.error(peer, query, [203, '`find_node` missing required `a.target` field'])

    this.emit('find_node', target)

    const nodes = this.#rpc.nodes.closest(target, Math.min(this.#rpc.k, 8))
    this.#rpc.response(peer, query, { id: this.#rpc.id }, nodes)
  }

  #ongetpeers(query: KRpcMessage, peer: KRpcPeer) {
    const host = peer.address || peer.host
    const infoHash = query.a!.info_hash
    if (!infoHash)
      return this.#rpc.error(peer, query, [203, '`get_peers` missing required `a.info_hash` field'])

    this.emit('get_peers', infoHash)

    const key = infoHash.toString('hex')
    const peers = this.#peers.get(key, host.includes(':') ? 18 : 6, query.a!.noseed === 1)
    const filters = query.a!.scrape === 1 ? this.#peers.filters(key) : undefined
    const r = {
      id: this.#rpc.id,
      token: this.#generateToken(host),
      ...(peers.length ? { values: peers } : {}),
      ...(filters ? { BFsd: filters.BFsd, BFpe: filters.BFpe } : {}),
    }
    // BEP 32 can return both families, on top of 512 bytes of scrape filters.
    const count = Math.min(this.#rpc.k, filters ? 4 : 8)
    this.#rpc.response(peer, query, r, this.#rpc.nodes.closest(infoHash, count))
  }

  #onannouncepeer(query: KRpcMessage, peer: KRpcPeer) {
    const host = peer.address || peer.host
    const port = query.a!.implied_port ? peer.port : query.a!.port
    if (!port || typeof port !== 'number' || port <= 0 || port > 65535) return
    const infoHash = query.a!.info_hash
    const token = query.a!.token
    if (infoHash?.length !== this.#hashLength || !token) return

    if (!this.#validateToken(host, token)) {
      return this.#rpc.error(peer, query, [203, 'cannot `announce_peer` with bad token'])
    }

    this.emit('announce_peer', infoHash, { host, port: peer.port })

    this.#addPeer({ host, port }, infoHash, { host, port: peer.port }, query.a!.seed === 1)
    if (this.destroyed) return
    this.#rpc.response(peer, query, { id: this.#rpc.id })
  }

  #addPeer(
    peer: { host: string; port: number },
    infoHash: Buffer,
    from: { host: string; port: number },
    seed: boolean
  ): void {
    this.#peers.add(infoHash.toString('hex'), encodePeer(peer.host, peer.port), seed)
    this.emit('announce', peer, infoHash, from)
  }

  #onget(query: KRpcMessage, peer: KRpcPeer) {
    const host = peer.address || peer.host
    const target = query.a!.target
    if (!target) return
    const token = this.#generateToken(host)
    const value = this.#values.get(target.toString('hex'))

    this.emit('get', target, value || null)

    if (!value) {
      const nodes = this.#rpc.nodes.closest(target, Math.min(this.#rpc.k, 8))
      this.#rpc.response(peer, query, { id: this.#rpc.id, token }, nodes)
    } else {
      this.#rpc.response(peer, query, createGetResponse(this.#rpc.id, token, value))
    }
  }

  #onput(query: KRpcMessage, peer: KRpcPeer) {
    const host = peer.address || peer.host

    const a = query.a
    if (!a) return
    const v = a.v
    if (!v) return
    const id = a.id
    if (!id) return

    const token = a.token
    if (!token) return

    if (!this.#validateToken(host, token)) {
      return this.#rpc.error(peer, query, [203, 'cannot `put` with bad token'])
    }
    if (Buffer.isBuffer(v) ? v.length > 1000 : encodeValue(v).length > 1000) {
      return this.#rpc.error(peer, query, [205, 'data payload too large'])
    }

    const { k, sig, seq } = a
    if (
      !Buffer.isBuffer(v) &&
      (k?.length !== 32 ||
        sig?.length !== 64 ||
        seq === undefined ||
        seq < 0 ||
        (a.salt?.length ?? 0) > 64)
    )
      return this.#rpc.error(peer, query, [203, 'Expected signed BEP 44 value'])
    if (
      (k || sig) &&
      (!k || !sig || typeof seq !== 'number' || seq < 0 || (a.salt?.length ?? 0) > 64)
    )
      return
    const key = k ? this.#hash(a.salt ? Buffer.concat([k, a.salt]) : k) : this.#hash(encodeValue(v))
    const keyHex = key.toString('hex')

    this.emit('put', key, v)

    if (k && sig && typeof seq === 'number') {
      const verify = this.#verify ?? verifyItem
      if (!verify(sig, encodeSigData({ v, seq, ...(a.salt ? { salt: a.salt } : {}) }), k)) return
      const prev = this.#values.get(keyHex)
      if (prev && typeof a.cas === 'number' && prev.seq !== a.cas) {
        return this.#rpc.error(peer, query, [301, 'CAS mismatch, re-read and try again'])
      }
      if (prev && typeof prev.seq === 'number' && !(seq > prev.seq)) {
        return this.#rpc.error(peer, query, [302, 'sequence number less than current'])
      }
      this.#values.set(keyHex, {
        v,
        k,
        ...(a.salt ? { salt: a.salt } : {}),
        sig,
        seq,
        id,
      })
    } else {
      this.#values.set(keyHex, { v, id })
    }

    this.#rpc.response(peer, query, { id: this.#rpc.id })
  }

  #bootstrap(populate: boolean) {
    const ready = (): void => {
      if (this.destroyed || this.ready) return

      this.#debug('emit ready')
      this.ready = true
      this.emit('ready')
    }

    if (!populate) return queueMicrotask(ready)

    this.#rpc.populate(
      this.#rpc.id,
      {
        q: 'find_node',
        a: {
          id: this.#rpc.id,
          target: this.#rpc.id,
        },
      },
      ready
    )
  }

  #closest(
    target: Buffer,
    message: KRpcQuery,
    onmessage: ((message: KRpcMessage, node: KRpcNode) => boolean) | null,
    cb: (err: Error | null, n?: number) => void
  ) {
    if (target.length !== this.#hashLength) {
      queueMicrotask(() => cb(new Error('Invalid DHT target length')))
      return
    }
    const done = (err: Error | null, _n?: number): void => {
      if (err) return cb(err)
      this.#tables.set(target.toString('hex'), table)
      this.#debug('visited %d nodes', _n)
      cb(null, _n)
    }
    const onreply = (message: KRpcMessage, node: KRpcNode): boolean => {
      if (!message.r) return true

      if (
        message.r.token &&
        message.r.id &&
        Buffer.isBuffer(message.r.id) &&
        message.r.id.length === this.#hashLength &&
        validId(message.r.id, node.host || node.address!)
      ) {
        this.#debug('found node %s (target: %s)', message.r.id, target)
        table.add({
          id: message.r.id,
          host: node.host || node.address!,
          port: node.port,
          token: message.r.token,
        })
      }

      if (!onmessage) return true
      return onmessage(message, node)
    }

    const table = new RoutingTable(target, this.#rpc.k)

    this.#rpc.closest(target, message, onreply, done)
  }

  #debug(format: string, ...args: unknown[]): void {
    if (!debug.enabled) return
    const newArgs = args.map((arg) => (Buffer.isBuffer(arg) ? arg.toString('hex') : arg))
    newArgs.unshift(`[${this.nodeId.toString('hex').substring(0, 7)}] ${format}`)
    ;(debug as (...a: unknown[]) => void)(...newArgs)
  }

  #validateToken(host: string, token: Buffer): boolean {
    const tokenA = this.#generateToken(host, this.#secrets![0])
    const tokenB = this.#generateToken(host, this.#secrets![1])
    return token.equals(tokenA) || token.equals(tokenB)
  }

  #generateToken(host: string, secret?: Buffer): Buffer {
    if (!secret) secret = this.#secrets![0]
    return this.#hash(Buffer.concat([Buffer.from(host), secret]))
  }

  #rotateSecrets() {
    if (!this.#secrets) {
      this.#secrets = [
        Buffer.from(randomBytes(this.#hashLength)),
        Buffer.from(randomBytes(this.#hashLength)),
      ]
    } else {
      this.#secrets[1] = this.#secrets[0]
      this.#secrets[0] = Buffer.from(randomBytes(this.#hashLength))
    }
  }
}

function noop() {}

function sha1(buf: Buffer | Uint8Array): Buffer {
  return Buffer.from(sha1Noble(buf instanceof Uint8Array ? buf : new Uint8Array(buf)))
}

function createGetResponse(
  id: Buffer,
  token: Buffer | null | undefined,
  value: TableValue
): GetValueResponse {
  const r: GetValueResponse = { id, ...(token ? { token } : {}), v: value.v }
  if (value.sig) {
    r.sig = value.sig
    if (value.k) r.k = value.k
    if (typeof value.seq === 'number') r.seq = value.seq
  }
  return r
}

function decodePeers(buf: Buffer[]): Array<{ host: string; port: number }> {
  const peers: Array<{ host: string; port: number }> = []

  for (const value of buf) {
    const peer = decodePeer(value)
    if (peer) peers.push(peer)
  }
  return peers
}

function toNode(node: KRpcNode): { host: string; port: number } {
  return {
    host: node.host!,
    port: node.port!,
  }
}

/** BEP 52: DHT uses 20-byte info_hash; truncate full SHA-256 if 32 bytes are passed. */
function normalizeDhtInfoHash(buf: Buffer): Buffer {
  if (buf.length === 32) return buf.subarray(0, 20)
  return buf
}

export interface DHTNode {
  id?: Buffer | string
  host: string
  port: number
}

export interface DHTOptions {
  /** BEP 32. Defaults to dual stack when IPv6 is available. */
  family?: 4 | 6 | 'dual'
  /** Local IP to use when listen() is called without an explicit address. */
  bindAddress?: string
  /** BEP 43 lookup-only mode. */
  readOnly?: boolean
  bootstrap?: boolean | string | string[]
  nodes?: string | string[] | DHTNode[]
  id?: Buffer | string
  nodeId?: Buffer | string
  host?: string | false | null
  maxTables?: number
  maxValues?: number
  maxPeers?: number
  maxAge?: number
  hash?: (buf: Buffer) => Buffer
  verify?: (sig: Buffer, data: Buffer, key: Buffer) => boolean
  socket?: import('node:dgram').Socket
  timeout?: number
  krpc?: KRpc
  timeBucketOutdated?: number
  concurrency?: number
  backgroundConcurrency?: number
  k?: number
}

export interface DHTPeer {
  host: string
  port: number
}

export interface PutOptions {
  topic?: boolean
  v: DhtValue | string
  k?: Buffer
  seq?: number
  sign?: (data: Buffer) => Buffer
  sig?: Buffer
  salt?: Buffer
  cas?: number
}

export interface GetOptions {
  verify?: (sig: Buffer, data: Buffer, key: Buffer) => boolean
  salt?: Buffer
  cache?: boolean
}

export interface GetValue {
  v: DhtValue
  id?: Buffer
  k?: Buffer
  sig?: Buffer
  seq?: number
  salt?: Buffer
  token?: Buffer
}
