import { hash } from 'uint8-util'
import { expect, test } from 'vitest'

import { pieceSubtreeRootFromBytes } from '@z-torrent/core/merkle-tree'

import { verifyPiece } from '../src/lib/piece-verification.js'

test('hybrid pieces require both the unpadded v2 root and the full v1 hash', async () => {
  const pieceLength = 16384
  const data = new Uint8Array(pieceLength)
  data.set([1, 2, 3])
  const roots = [pieceSubtreeRootFromBytes(data.subarray(0, 3), pieceLength, true)]
  const hashes = [await hash(data, 'hex')]
  const torrent = {
    version: 'hybrid' as const,
    pieceLength,
    v2FileLayout: [
      { path: ['a'], displayPath: 'a', length: 3, byteOffset: 0, startPiece: 0, endPiece: 0 },
    ],
  }
  expect(await verifyPiece(torrent, hashes, roots, 0, data)).toBe(true)
  expect(await verifyPiece(torrent, hashes, [], 0, data)).toBe(false)
  data[3] = 1
  expect(await verifyPiece(torrent, hashes, roots, 0, data)).toBe(false)
  expect(await verifyPiece({ ...torrent, version: 'v2' }, [], roots, 0, data)).toBe(true)
})
