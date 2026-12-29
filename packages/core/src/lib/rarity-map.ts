import Wire from '../protocol/index.js'
import type { TorrentWire } from './types.js'

/** Wire extends streamx Duplex but uses BitTorrent event names; avoid strict StreamEvents from @types/streamx. */
type WireEventTarget = {
  on(event: string, fn: (...args: unknown[]) => void): void
  once(event: string, fn: (...args: unknown[]) => void): void
  removeListener(event: string, fn: (...args: unknown[]) => void): void
}

export class RarityMap {
  #closeHandlers = new WeakMap<Wire, () => void>()
  #torrent: TorrentWire | null
  readonly #numPieces: number
  #pieces: number[] | null
  #onWireBound: ((wire: Wire) => void) | null
  #onWireHave: ((index: number) => void) | null
  #onWireBitfield: (() => void) | null

  constructor(torrent: TorrentWire) {
    this.#torrent = torrent
    this.#numPieces = torrent.pieces.length
    this.#pieces = new Array(this.#numPieces).fill(0)

    this.#onWireBound = (wire: Wire) => {
      this.recalculate()
      this.#initWire(wire)
    }
    this.#onWireHave = (index: number) => {
      if (this.#pieces && index >= 0 && index < this.#numPieces) {
        this.#pieces[index] = (this.#pieces[index] ?? 0) + 1
      }
    }
    this.#onWireBitfield = () => {
      this.recalculate()
    }

    this.#torrent.wires.forEach((w) => {
      this.#initWire(w as Wire)
    })
    this.#torrent.on('wire', this.#onWireBound as (...args: unknown[]) => void)
    this.recalculate()
  }

  /** A starting cursor selects the first rarest match instead of randomizing ties. */
  getRarestPiece(pieceFilterFunc?: (index: number) => boolean, start?: number): number {
    if (!this.#pieces) return -1

    let candidates: number[] = []
    let min = Infinity

    for (let offset = 0; offset < this.#numPieces; ++offset) {
      const i = start === undefined ? offset : (start + offset) % this.#numPieces
      if (pieceFilterFunc && !pieceFilterFunc(i)) continue

      const availability = this.#pieces[i] ?? 0
      if (start !== undefined && availability === 0) return i
      if (availability === min && start === undefined) {
        candidates.push(i)
      } else if (availability < min) {
        candidates = [i]
        min = availability
      }
    }

    if (candidates.length) {
      return candidates[(Math.random() * candidates.length) | 0] ?? -1
    }
    return -1
  }

  /** Remove one copy on a BEP 54 withdrawal or disconnect. */
  withdraw(index: number): void {
    if (this.#pieces && index >= 0 && index < this.#numPieces && this.#pieces[index]! > 0) {
      this.#pieces[index]!--
    }
  }

  destroy(): void {
    if (!this.#torrent) return
    this.#torrent.removeListener('wire', this.#onWireBound as (...args: unknown[]) => void)
    this.#torrent.wires.forEach((wire) => {
      this.#cleanupWireEvents(wire as Wire)
    })
    this.#torrent = null
    this.#pieces = null

    this.#onWireBound = null
    this.#onWireHave = null
    this.#onWireBitfield = null
  }

  #initWire(wire: Wire): void {
    const onClose = (): void => {
      this.#cleanupWireEvents(wire)
      if (this.#pieces) {
        for (let i = 0; i < this.#numPieces; ++i) {
          if (wire.peerPieces?.get(i)) this.withdraw(i)
        }
      }
    }

    const streamWire = wire as unknown as WireEventTarget
    streamWire.on('have', this.#onWireHave as (...args: unknown[]) => void)
    streamWire.on('bitfield', this.#onWireBitfield as (...args: unknown[]) => void)
    this.#closeHandlers.set(wire, onClose)
    streamWire.once('close', onClose)
  }

  recalculate(): void {
    if (!this.#pieces || !this.#torrent) return
    this.#pieces.fill(0)

    for (const wire of this.#torrent.wires) {
      const w = wire as Wire
      for (let i = 0; i < this.#numPieces; ++i) {
        if (w.peerPieces?.get(i)) this.#pieces[i] = (this.#pieces[i] ?? 0) + 1
      }
    }
  }

  #cleanupWireEvents(wire: Wire): void {
    const streamWire = wire as unknown as WireEventTarget
    if (this.#onWireHave)
      streamWire.removeListener('have', this.#onWireHave as (...args: unknown[]) => void)
    if (this.#onWireBitfield)
      streamWire.removeListener('bitfield', this.#onWireBitfield as (...args: unknown[]) => void)
    const onClose = this.#closeHandlers.get(wire)
    if (onClose) streamWire.removeListener('close', onClose)
    this.#closeHandlers.delete(wire)
  }
}
