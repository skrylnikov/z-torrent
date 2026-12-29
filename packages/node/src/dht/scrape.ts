import { sha1 } from '@noble/hashes/sha1'

/** BEP 33 estimates count distinct IP addresses in each category. */
export interface DhtScrape {
  seeds: number
  peers: number
  responses: number
}

const LENGTH = 256
const BITS = LENGTH * 8

function count(filter: Buffer): number {
  let zeros = BITS
  for (let byte of filter) {
    while (byte) {
      byte &= byte - 1
      zeros--
    }
  }
  if (zeros === BITS) return 0
  return Math.round(Math.log(Math.max(1, zeros) / BITS) / (2 * Math.log1p(-1 / BITS)))
}

export class ScrapeFilters {
  readonly BFsd = Buffer.alloc(LENGTH)
  readonly BFpe = Buffer.alloc(LENGTH)
  #responses = 0

  add(ip: Uint8Array, seed: boolean): void {
    const filter = seed ? this.BFsd : this.BFpe
    const hash = sha1(ip)
    for (const i of [0, 2]) {
      const bit = (hash[i]! | (hash[i + 1]! << 8)) % BITS
      filter[bit >> 3] = filter[bit >> 3]! | (1 << (bit & 7))
    }
  }

  merge(seeds?: Buffer, peers?: Buffer): void {
    if (
      seeds?.length !== LENGTH ||
      peers?.length !== LENGTH ||
      seeds.every((byte) => byte === 255) ||
      peers.every((byte) => byte === 255)
    )
      return
    for (let i = 0; i < LENGTH; i++) {
      this.BFsd[i] = this.BFsd[i]! | seeds[i]!
      this.BFpe[i] = this.BFpe[i]! | peers[i]!
    }
    this.#responses++
  }

  result(): DhtScrape | null {
    if (!this.#responses) return null
    return { seeds: count(this.BFsd), peers: count(this.BFpe), responses: this.#responses }
  }
}
