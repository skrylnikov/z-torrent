import { arr2hex, equal, hash } from 'uint8-util'

import { pieceSubtreeRootFromBytes } from '../merkle-tree/index.js'
import type { Torrent } from './torrent.js'

export async function verifyPiece(
  torrent: Pick<Torrent, 'pieceLength' | 'version' | 'v2FileLayout'>,
  hashes: readonly (string | Uint8Array)[],
  roots: readonly Uint8Array[] | undefined,
  index: number,
  u8: Uint8Array
): Promise<boolean> {
  if (roots) {
    const file = torrent.v2FileLayout?.find(
      (f) => f.length && index >= f.startPiece && index <= f.endPiece
    )
    const expected = roots[index]
    if (!file || !expected) return false
    const length = Math.min(
      file.length + file.byteOffset - index * torrent.pieceLength,
      torrent.pieceLength
    )
    const computed = pieceSubtreeRootFromBytes(
      u8.subarray(0, length),
      torrent.pieceLength,
      index === file.startPiece
    )
    if (!equal(computed, expected)) return false
    if (torrent.version === 'v2') return true
  }
  const hex = await hash(u8 as Uint8Array<ArrayBuffer>, 'hex')
  const expected = hashes[index]
  if (expected === undefined) return false
  const expectedHex = typeof expected === 'string' ? expected : arr2hex(expected)
  return hex === expectedHex
}
