import { randomOrder } from '@z-torrent/core/utils'

import { ScrapeFilters } from './scrape.js'

const SAMPLE_LIMIT = 24
const MAX_PER_HASH = 6000

interface Swarm {
  peers: Map<string, { addr: Buffer; seed: boolean }>
  filters?: ScrapeFilters
}

export class PeerCache {
  #sample: { hashes: string[]; expires: number } | undefined
  readonly #byHash = new Map<string, Swarm>()
  readonly #announcements = new Map<string, { hash: string; time: number }>()

  constructor(
    private readonly maxPeers: number,
    private readonly maxAge: number
  ) {}

  #prune(now: number): void {
    for (const [key, { hash, time }] of this.#announcements) {
      if (this.#announcements.size <= this.maxPeers && (!this.maxAge || now - time < this.maxAge))
        break
      this.#announcements.delete(key)
      const swarm = this.#byHash.get(hash)!
      swarm.peers.delete(key)
      delete swarm.filters
      if (!swarm.peers.size) this.#byHash.delete(hash)
    }
  }

  add(hash: string, addr: Buffer, seed = false): void {
    const time = Date.now()
    this.#prune(time)
    const key = hash + ':' + addr.subarray(0, -2).toString('hex')
    let swarm = this.#byHash.get(hash)
    if (!swarm) {
      swarm = { peers: new Map() }
      this.#byHash.set(hash, swarm)
    }
    const previous = swarm.peers.get(key)
    if (previous) swarm.peers.delete(key)
    else if (swarm.peers.size >= MAX_PER_HASH) {
      const oldest = swarm.peers.keys().next().value!
      swarm.peers.delete(oldest)
      this.#announcements.delete(oldest)
    }
    if (previous?.seed !== seed) delete swarm.filters
    swarm.peers.set(key, { addr, seed })
    this.#announcements.delete(key)
    this.#announcements.set(key, { hash, time })
    this.#prune(time)
  }

  get(hash: string, size?: 6 | 18, noseed = false): Buffer[] {
    this.#prune(Date.now())
    const swarm = this.#byHash.get(hash)
    if (!swarm) return []
    const peers = [...swarm.peers.values()].filter(({ addr }) => !size || addr.length === size)
    const sample = (items: typeof peers, limit: number): Buffer[] =>
      randomOrder(items)
        .take(limit)
        .toArray()
        .map(({ addr }) => addr)
    if (!noseed) return sample(peers, 100)
    const preferred = sample(
      peers.filter((p) => !p.seed),
      100
    )
    if (preferred.length === 100) return preferred
    return preferred.concat(
      sample(
        peers.filter((p) => p.seed),
        100 - preferred.length
      )
    )
  }

  /** BEP 51 samples distinct live swarms, independently of the routing target. */
  sample(): { num: number; interval: number; samples: Buffer } {
    const now = Date.now()
    this.#prune(now)
    const num = this.#byHash.size
    const interval = num > SAMPLE_LIMIT ? 300 : 0
    if (
      !interval ||
      !this.#sample ||
      this.#sample.expires <= now ||
      this.#sample.hashes.some((hash) => !this.#byHash.has(hash))
    ) {
      const hashes = interval
        ? randomOrder([...this.#byHash.keys()])
            .take(SAMPLE_LIMIT)
            .toArray()
        : [...this.#byHash.keys()]
      this.#sample = { hashes, expires: now + interval * 1000 }
    }
    return { num, interval, samples: Buffer.from(this.#sample.hashes.join(''), 'hex') }
  }

  filters(hash: string): ScrapeFilters | undefined {
    this.#prune(Date.now())
    const swarm = this.#byHash.get(hash)
    if (!swarm) return undefined
    if (!swarm.filters) {
      swarm.filters = new ScrapeFilters()
      for (const { addr, seed } of swarm.peers.values())
        swarm.filters.add(addr.subarray(0, -2), seed)
    }
    return swarm.filters
  }

  clear(): void {
    this.#sample = undefined
    this.#byHash.clear()
    this.#announcements.clear()
  }
}
