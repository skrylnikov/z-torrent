import { randomOrder } from '@z-torrent/core/utils'

export class PeerCache {
  readonly #byHash = new Map<string, Map<string, Buffer>>()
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
      const peers = this.#byHash.get(hash)!
      peers.delete(key)
      if (!peers.size) this.#byHash.delete(hash)
    }
  }

  add(hash: string, peer: Buffer): void {
    const time = Date.now()
    const key = hash + ':' + peer.toString('hex')
    let peers = this.#byHash.get(hash)
    if (!peers) {
      peers = new Map()
      this.#byHash.set(hash, peers)
    }
    peers.set(key, peer)
    this.#announcements.delete(key)
    this.#announcements.set(key, { hash, time })
    this.#prune(time)
  }

  get(hash: string): Buffer[] {
    this.#prune(Date.now())
    const peers = this.#byHash.get(hash)
    return peers
      ? randomOrder([...peers.values()])
          .take(100)
          .toArray()
      : []
  }

  clear(): void {
    this.#byHash.clear()
    this.#announcements.clear()
  }
}
