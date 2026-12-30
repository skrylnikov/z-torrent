import { Piece } from '../utils/piece.js'

import type { SelectionItem, Selections } from '../selections.js'

const PIPELINE_DURATION = 0.5

interface RequestSource {
  pieceLength: number
  maxWebConns: number
  bitfield: { get(index: number): boolean } | null
}

interface RequestPeer {
  destroyed?: boolean
  type?: string | null
  peerChoking?: boolean
  peerAllowedFastSet?: readonly number[]
  peerPieces?: { get(index: number): boolean }
  downloadSpeed?: () => number
  peerExtendedHandshake?: { [key: string]: unknown } | null
  requests?: { length: number }
}

export class RequestScheduler<W extends RequestPeer = RequestPeer> {
  private _cursors = new WeakMap<SelectionItem, number>()

  constructor(private readonly _request: (wire: W, piece: number) => boolean) {}

  reset(): void {
    this._cursors = new WeakMap()
  }

  schedule(wire: W, selections: Selections, torrent: RequestSource, playbackBps = 0): boolean {
    if (wire.destroyed) return false
    const isWebSeed = wire.type === 'webSeed'
    if (wire.peerChoking && !wire.peerAllowedFastSet?.length) return false
    const speed = typeof wire.downloadSpeed === 'function' ? wire.downloadSpeed() : 0
    const bytes = PIPELINE_DURATION * Math.max(0, speed)
    const reqq = wire.peerExtendedHandshake?.['reqq']
    const cap =
      typeof reqq === 'number' && Number.isSafeInteger(reqq) && reqq > 0 ? Math.min(reqq, 128) : 128
    let target: number
    if (isWebSeed) {
      target = Math.min(1 + Math.ceil(bytes / torrent.pieceLength), torrent.maxWebConns)
    } else if (playbackBps) {
      // Start up to one piece immediately. Shorten the queue once the peer can sustain playback.
      const initial = Math.min(
        16,
        Math.ceil(Math.min(torrent.pieceLength, playbackBps / 4) / Piece.BLOCK_LENGTH)
      )
      const queue = Math.min(bytes, Math.max(bytes / 2, playbackBps / 2))
      target = Math.min(cap, Math.max(2, initial, 1 + Math.ceil(queue / Piece.BLOCK_LENGTH)))
    } else {
      target = Math.min(cap, Math.max(4, 2 + Math.ceil(bytes / Piece.BLOCK_LENGTH)))
    }
    if ((wire.requests?.length ?? 0) >= target || !torrent.bitfield) return false

    // Stream from the beginning of each range, then fill regular selections backwards.
    const order = [2, 1, 0] as const
    for (const priority of order) {
      const wantStream = priority !== 0
      for (let i = 0; i < selections.length; i++) {
        const next = selections.get(i)
        if (!next || !!next.isStreamSelection !== wantStream) continue
        if (wantStream && (next.priority ?? 1) !== priority) continue
        const start = next.from + next.offset
        const end = next.to
        const step = wantStream ? 1 : -1
        let cursor = this._cursors.get(next) ?? (wantStream ? start : end)
        for (let piece = cursor; piece >= start && piece <= end; piece += step) {
          if (!torrent.bitfield.get(piece)) {
            // A different peer may have this piece. Never skip it for the whole selection.
            if (wire.peerChoking && !wire.peerAllowedFastSet?.includes(piece)) continue
            if (!wire.peerPieces?.get(piece)) continue
            if (this._request(wire, piece)) return true
          }
          // Only advance past a contiguous run of verified or fully reserved pieces.
          if (piece === cursor) {
            cursor += step
            this._cursors.set(next, cursor)
          }
        }
      }
    }
    return false
  }
}
