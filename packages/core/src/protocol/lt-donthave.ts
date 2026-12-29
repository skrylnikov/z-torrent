import { EventEmitter } from 'eventemitter3'

import type Wire from './index.js'
import { getUint32, setUint32 } from './message-codec.js'

/** BEP 54 lets a peer withdraw an advertised piece. */
export class LtDontHave extends EventEmitter<{ donthave: [number] }> {
  readonly #wire: Wire

  constructor(wire: Wire) {
    super()
    this.#wire = wire
  }

  get name(): string {
    return 'lt_donthave'
  }

  onHandshake(): void {}
  onExtendedHandshake(): void {}

  onMessage(data: Uint8Array): void {
    if (data.length !== 4) return
    const index = getUint32(data) >>> 0
    if (!this.#wire.peerPieces.get(index)) return
    this.#wire.peerPieces.set(index, false)
    this.emit('donthave', index)
    if (!this.#wire.hasFast) this.#wire._rejectPieceRequests(index)
  }

  donthave(index: number): void {
    if (!this.#wire.peerExtendedMapping[this.name]) return
    const data = new Uint8Array(4)
    setUint32(data, 0, index)
    this.#wire.extended(this.name, data)
    for (const request of this.#wire.peerRequests.slice()) {
      if (request.piece !== index) continue
      if (this.#wire.hasFast) this.#wire.reject(index, request.offset, request.length)
      else this.#wire._pull(this.#wire.peerRequests, index, request.offset, request.length)
    }
  }
}
