import { EventEmitter } from 'node:events'

import { bindId, validId } from './identity.js'
import type { KRpcNode } from './codec.js'

type Contact = KRpcNode & { id: Buffer }

export class RoutingTable extends EventEmitter<{
  ping: [Contact[], Contact]
  added: [Contact]
  removed: [Contact]
  updated: [Contact, Contact]
}> {
  readonly metadata = { lastChange: Date.now() }
  readonly #ipv4: Contact[][] = [[]]
  readonly #ipv6: Contact[][] = [[]]
  readonly #ids = new Map<Contact[][], Buffer>()
  readonly #legacy = new WeakSet<Contact>()

  constructor(
    readonly localNodeId: Buffer,
    readonly numberOfNodesPerKBucket: number,
    readonly numberOfNodesToPing = 3,
    readonly distantBucketSize = numberOfNodesPerKBucket
  ) {
    super()
  }

  idFor(host: string): Buffer {
    return this.#ids.get(host.includes(':') ? this.#ipv6 : this.#ipv4) ?? this.localNodeId
  }

  rebind(host: string): void {
    const id = bindId(this.localNodeId, host)
    if (id.equals(this.idFor(host))) return
    const buckets = host.includes(':') ? this.#ipv6 : this.#ipv4
    this.#ids.set(buckets, id)
    const contacts = buckets.flat()
    buckets.splice(0, buckets.length, [])
    for (const contact of contacts) {
      if (!contact.id.equals(id)) this.#insert(contact, true)
    }
  }

  // Only the bucket containing our ID splits. Other buckets share a fixed prefix length.
  #prefix(id: Buffer, local: Buffer): number {
    if (id.length !== this.localNodeId.length) throw new Error('Invalid DHT contact ID length')
    for (let i = 0; i < id.length; i++) {
      const diff = id[i]! ^ local[i]!
      if (diff) return i * 8 + Math.clz32(diff) - 24
    }
    return id.length * 8
  }

  #bucket(id: Buffer, buckets: Contact[][]): Contact[] {
    return buckets[
      Math.min(this.#prefix(id, this.#ids.get(buckets) ?? this.localNodeId), buckets.length - 1)
    ]!
  }

  add(node: Contact): this {
    if (!validId(node.id, node.host)) this.#legacy.add(node)
    return this.#insert(node, false)
  }

  #insert(node: Contact, rebuilding: boolean): this {
    const buckets = node.host.includes(':') ? this.#ipv6 : this.#ipv4
    const bucket = this.#bucket(node.id, buckets)
    const capacity =
      bucket === buckets.at(-1) || bucket === buckets.at(-2)
        ? this.numberOfNodesPerKBucket
        : this.distantBucketSize
    const index = bucket.findIndex((other) => other.id.equals(node.id))
    if (index >= 0) {
      if (this.#legacy.has(node) && !this.#legacy.has(bucket[index]!)) return this
      const [old] = bucket.splice(index, 1)
      bucket.push(node)
      this.emit('updated', old!, node)
    } else if (bucket.length < capacity) {
      bucket.push(node)
      if (!rebuilding) this.emit('added', node)
    } else if (bucket === buckets.at(-1)) {
      const depth = buckets.length - 1
      if (depth > 0) buckets[depth - 1]!.splice(this.distantBucketSize)
      buckets[depth] = []
      buckets.push([])
      for (const contact of bucket) this.#bucket(contact.id, buckets).push(contact)
      return this.#insert(node, rebuilding)
    } else if (!this.#legacy.has(node)) {
      const legacy = bucket.findIndex((other) => this.#legacy.has(other))
      if (legacy >= 0) {
        const [old] = bucket.splice(legacy, 1, node)
        if (!rebuilding) {
          this.emit('removed', old!)
          this.emit('added', node)
        }
      } else if (!rebuilding) this.emit('ping', bucket.slice(0, this.numberOfNodesToPing), node)
    }
    return this
  }

  #tables(host?: string): Contact[][][] {
    if (!host) return [this.#ipv4, this.#ipv6]
    return [host.includes(':') ? this.#ipv6 : this.#ipv4]
  }

  get(id: Buffer, host?: string): Contact | null {
    for (const table of this.#tables(host)) {
      const node = this.#bucket(id, table).find((node) => node.id.equals(id))
      if (node) return node
    }
    return null
  }

  remove(id: Buffer, host?: string): this {
    for (const table of this.#tables(host)) {
      const bucket = this.#bucket(id, table)
      const index = bucket.findIndex((node) => node.id.equals(id))
      if (index >= 0) this.emit('removed', bucket.splice(index, 1)[0]!)
    }
    return this
  }

  toArray(): Contact[] {
    return [...this.#ipv4, ...this.#ipv6].flat()
  }

  count(): number {
    return [...this.#ipv4, ...this.#ipv6].reduce((sum, bucket) => sum + bucket.length, 0)
  }

  closest(target: Buffer, count = Infinity): Contact[] {
    // Each family has its own k closest contacts, including when both use the same ID.
    let v4 = 0
    let v6 = 0
    // Compare XOR distances byte by byte to preserve all 160 bits.
    return this.toArray()
      .sort((a, b) => {
        const compliance = Number(this.#legacy.has(a)) - Number(this.#legacy.has(b))
        if (compliance) return compliance
        for (let i = 0; i < target.length; i++) {
          const diff = (a.id[i]! ^ target[i]!) - (b.id[i]! ^ target[i]!)
          if (diff) return diff
        }
        return 0
      })
      .filter((node) => (node.host.includes(':') ? ++v6 <= count : ++v4 <= count))
  }
}
