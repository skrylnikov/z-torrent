import { arr2hex } from 'uint8-util'

import type { File } from './file.js'
import { readChunks } from './store-iterator.js'
import type { Torrent } from './torrent.js'

export function related(a: Torrent, b: Torrent): boolean {
  return !!(
    a.similar?.includes(b.infoHash) ||
    b.similar?.includes(a.infoHash) ||
    a.collections?.some((name) => b.collections?.includes(name))
  )
}

type Hashes = readonly (string | Uint8Array)[]
function key(hash: string | Uint8Array): string {
  return typeof hash === 'string' ? hash : arr2hex(hash)
}

/** Index one related torrent at a time and assemble only selected, missing pieces. */
export async function* reuseCandidates(
  src: Torrent,
  dst: Torrent,
  sourceHashes: Hashes,
  targetHashes: Hashes
): AsyncGenerator<{ index: number; data: Uint8Array; payload: number }> {
  const pieces = new Map<string, number>()
  for (const [i, hash] of sourceHashes.entries()) {
    if (src.bitfield!.get(i)) pieces.set(key(hash), i)
  }
  const names = new Map<string, File>()
  const digests = new Map<string, File>()
  for (const file of src.files) {
    if (!file.length) continue
    names.set(file.name, file)
    if (file.attributes?.sha1) digests.set(file.attributes.sha1 + ':' + file.length, file)
  }

  let first = 0
  for (const { from, to } of dst.getPieceSelectionRanges().sort((a, b) => a.from - b.from)) {
    pieceLoop: for (let index = from; index <= to; index++) {
      if (src.destroyed || dst.destroyed) return
      const piece = dst.pieces[index]
      if (!piece) continue
      const start = index * dst.pieceLength
      const end = start + piece.length
      while (first < dst.files.length && dst.files[first]!._endPiece < index) first++
      const match = pieces.get(key(targetHashes[index]!))
      const ranges: { offset: number; length: number; at: number }[] = []
      let payload = 0
      for (let j = first; j < dst.files.length; j++) {
        const file = dst.files[j]!
        if (file.offset >= end) break
        if (!file.length) continue
        const pos = Math.max(0, start - file.offset)
        const length = Math.min(file.length - pos, end - file.offset - pos)
        const at = file.offset + pos - start
        let offset: number
        if (match !== undefined) {
          offset = match * src.pieceLength + at
        } else {
          const sha1 = file.attributes?.sha1
          const old = (sha1 && digests.get(sha1 + ':' + file.length)) || names.get(file.name)
          if (!old || pos + length > old.length) continue pieceLoop
          offset = old.offset + pos
        }
        const last = Math.floor((offset + length - 1) / src.pieceLength)
        for (let i = Math.floor(offset / src.pieceLength); i <= last; i++)
          if (!src.bitfield!.get(i)) continue pieceLoop
        payload += length
        ranges.push({ offset, length, at })
      }
      if (!payload) continue
      const data = new Uint8Array(piece.length)
      try {
        for (const { offset, length, at } of ranges) {
          let cursor = at
          for await (const chunk of readChunks(src.store, src.pieceLength, offset, length)) {
            data.set(chunk, cursor)
            cursor += chunk.length
          }
        }
      } catch {
        // A removed source or unreadable local file is a cache miss.
        continue
      }
      yield { index, data, payload }
    }
  }
}
