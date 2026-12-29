import { EventEmitter } from 'node:events'

import type { KRpcNode } from './codec.js'

type Contact = KRpcNode & { id: Buffer }

export class RoutingTable extends EventEmitter<{
  ping: [Contact[], Contact]
  added: [Contact]
  removed: [Contact]
  updated: [Contact, Contact]
}> {
  readonly metadata = { lastChange: Date.now() }
  readonly #buckets: Contact[][] = [[]]

  constructor(
    readonly localNodeId: Buffer,
    readonly numberOfNodesPerKBucket: number,
    readonly numberOfNodesToPing = 3
  ) {
    super()
  }

  // Only the bucket containing our ID splits. Other buckets share a fixed prefix length.
  #prefix(id: Buffer): number {
    if (id.length !== this.localNodeId.length) throw new Error('Invalid DHT contact ID length')
    for (let i = 0; i < id.length; i++) {
      const diff = id[i]! ^ this.localNodeId[i]!
      if (diff) return i * 8 + Math.clz32(diff) - 24
    }
    return id.length * 8
  }

  #bucket(id: Buffer): Contact[] {
    return this.#buckets[Math.min(this.#prefix(id), this.#buckets.length - 1)]!
  }

  add(node: Contact): this {
    const bucket = this.#bucket(node.id)
    const index = bucket.findIndex((other) => other.id.equals(node.id))
    if (index >= 0) {
      const [old] = bucket.splice(index, 1)
      bucket.push(node)
      this.emit('updated', old!, node)
    } else if (bucket.length < this.numberOfNodesPerKBucket) {
      bucket.push(node)
      this.emit('added', node)
    } else if (bucket === this.#buckets.at(-1)) {
      const depth = this.#buckets.length - 1
      this.#buckets[depth] = []
      this.#buckets.push([])
      for (const contact of bucket) this.#bucket(contact.id).push(contact)
      return this.add(node)
    } else {
      this.emit('ping', bucket.slice(0, this.numberOfNodesToPing), node)
    }
    return this
  }

  get(id: Buffer): Contact | null {
    return this.#bucket(id).find((node) => node.id.equals(id)) ?? null
  }

  remove(id: Buffer): this {
    const bucket = this.#bucket(id)
    const index = bucket.findIndex((node) => node.id.equals(id))
    if (index >= 0) this.emit('removed', bucket.splice(index, 1)[0]!)
    return this
  }

  toArray(): Contact[] {
    return this.#buckets.flat()
  }

  count(): number {
    return this.#buckets.reduce((sum, bucket) => sum + bucket.length, 0)
  }

  closest(target: Buffer, count = Infinity): Contact[] {
    // Compare XOR distances byte by byte to preserve all 160 bits.
    return this.toArray()
      .sort((a, b) => {
        for (let i = 0; i < target.length; i++) {
          const diff = (a.id[i]! ^ target[i]!) - (b.id[i]! ^ target[i]!)
          if (diff) return diff
        }
        return 0
      })
      .slice(0, count)
  }
}
