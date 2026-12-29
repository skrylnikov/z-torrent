import type Wire from '../protocol/index.js'
import type { LtDontHave } from '../protocol/lt-donthave.js'

import type { RarityMap } from './rarity-map.js'

interface Offer {
  owner: Wire
  requested: boolean
  shared: boolean
}

/** BEP 16 reservations are shared by all connections to this torrent. */
export class SuperSeed {
  #offers = new Map<number, Offer>()
  #waiting = new Set<Wire>()
  #cursor = 0

  constructor(
    private readonly rarity: RarityMap,
    private readonly count: number
  ) {}

  attach(wire: Wire & { lt_donthave?: LtDontHave }): void {
    if (wire.hasFast) wire.haveNone()
    else wire.bitfield(new Uint8Array(Math.ceil(this.count / 8)))

    // A peer with no pieces may omit its initial bitfield.
    let ready = false
    const start = (): void => {
      if (ready || wire.destroyed) return
      ready = true
      clearTimeout(timer)
      this.#waiting.add(wire)
      this.#offer(wire)
    }
    const timer = setTimeout(start, 250)
    timer.unref?.()
    const inventory = (): void => {
      for (const index of this.#offers.keys()) {
        if (wire.peerPieces.get(index)) this.#observe(wire, index)
      }
      start()
    }
    wire.on('bitfield', inventory)
    wire.on('have-all', inventory)
    wire.once('have-none', start)
    wire.on('have', (index: number) => this.#observe(wire, index))
    wire.lt_donthave?.on('donthave', (index) => {
      const offer = this.#offers.get(index)
      if (offer?.owner === wire) {
        offer.requested = false
        offer.shared = false
      }
      if (this.#waiting.has(wire)) this.#offer(wire)
    })
    wire.once('close', () => {
      clearTimeout(timer)
      this.#waiting.delete(wire)
      for (const [index, offer] of this.#offers) {
        if (offer.owner === wire) {
          this.#release(index)
          break
        }
      }
    })
  }

  request(wire: Wire, index: number): boolean {
    const offer = this.#offers.get(index)
    if (offer?.owner !== wire || wire.peerPieces.get(index)) return false
    offer.requested = true
    return true
  }

  #observe(wire: Wire, index: number): void {
    const offer = this.#offers.get(index)
    if (!offer) return
    if (
      wire !== offer.owner &&
      offer.requested &&
      (!wire.peerId || wire.peerId !== offer.owner.peerId)
    )
      offer.shared = true
    if (offer.owner.peerPieces.get(index) && (!offer.requested || offer.shared)) {
      this.#waiting.add(offer.owner)
      this.#release(index)
    }
  }

  #release(index: number): void {
    this.#offers.delete(index)
    for (const wire of this.#waiting) this.#offer(wire)
  }

  #offer(wire: Wire): void {
    if (wire.destroyed || wire.isSeeder || this.#offers.size >= this.count) return
    const index = this.rarity.getRarestPiece(
      (i) => !this.#offers.has(i) && !wire.peerPieces.get(i),
      this.#cursor
    )
    if (index < 0) return
    this.#cursor = (index + 1) % this.count
    this.#waiting.delete(wire)
    this.#offers.set(index, { owner: wire, requested: false, shared: false })
    wire.have(index)
  }
}
