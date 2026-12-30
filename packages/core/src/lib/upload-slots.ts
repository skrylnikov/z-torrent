const RECHOKE_OPTIMISTIC_DURATION = 2

interface UploadPeer {
  downloadSpeed?: () => number
  uploadSpeed?: () => number
  amChoking?: boolean
  peerInterested?: boolean
  isSeeder?: boolean
  choke(): void
  unchoke(): void
}

export class UploadSlots {
  private _optimistic: UploadPeer | null = null
  private _remaining = 0

  constructor(private readonly _slots: number) {}

  get enabled(): boolean {
    return this._slots > 0
  }

  update(wires: readonly UploadPeer[]): void {
    const wireStack = wires
      .map((wire) => ({
        wire,
        random: Math.random(),
        downspeed: typeof wire.downloadSpeed === 'function' ? wire.downloadSpeed() : 0,
      }))
      .sort((objA, objB) => {
        if (objA.downspeed !== objB.downspeed) return objA.downspeed - objB.downspeed
        const aup = typeof objA.wire.uploadSpeed === 'function' ? objA.wire.uploadSpeed() : 0
        const bup = typeof objB.wire.uploadSpeed === 'function' ? objB.wire.uploadSpeed() : 0
        if (aup !== bup) return aup - bup
        if (objA.wire.amChoking !== objB.wire.amChoking) {
          return objA.wire.amChoking ? -1 : 1
        }
        return objA.random - objB.random
      })
      .map((obj) => obj.wire)

    if (this._remaining <= 0) {
      this._optimistic = null
    } else {
      this._remaining -= 1
    }

    let numInterestedUnchoked = 0
    while (wireStack.length > 0 && numInterestedUnchoked < this._slots - 1) {
      const wire = wireStack.pop()!
      if (wire.isSeeder || wire === this._optimistic) continue
      wire.unchoke()
      if (wire.peerInterested) numInterestedUnchoked++
    }

    if (this._optimistic === null && this._slots > 0) {
      const remaining = wireStack.filter((wire) => wire.peerInterested)
      if (remaining.length > 0) {
        const newOptimisticPeer = remaining[Math.floor(Math.random() * remaining.length)]!
        newOptimisticPeer.unchoke()
        this._optimistic = newOptimisticPeer
        this._remaining = RECHOKE_OPTIMISTIC_DURATION
      }
    }

    wireStack.filter((wire) => wire !== this._optimistic).forEach((wire) => wire.choke())
  }
}
