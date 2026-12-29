import { arr2hex, concat } from 'uint8-util'
import { expect, test } from 'vitest'

import { BEP52_BLOCK_SIZE, buildFileV2Merkle, sha256Data } from '@z-torrent/core/merkle-tree'

import { BitField } from '../src/protocol/bitfield.js'
import { hashResponse } from '../src/lib/hash-exchange.js'

test('leaf proofs use verified data and exclude inter-file padding', async () => {
  const block = BEP52_BLOCK_SIZE
  const pieceLength = block * 2
  const data = new Uint8Array(pieceLength + 7).fill(5)
  const { piecesRoot, pieceSubtreeRoots } = buildFileV2Merkle(data, pieceLength)
  const root = arr2hex(piecesRoot!)
  const bitfield = new BitField(2)
  bitfield.set(1, true)
  const source = {
    pieceLength,
    bitfield,
    pieceLayersByRootHex: { [root]: pieceSubtreeRoots },
    v2FileLayout: [
      {
        piecesRootHex: root,
        length: data.length,
        startPiece: 0,
        endPiece: 1,
        byteOffset: 0,
        path: ['a'],
        displayPath: 'a',
      },
    ],
    store: {
      get(index: number, opts: unknown, cb: (err: Error | null, data?: Uint8Array) => void): void {
        expect(index).toBe(1)
        expect(opts).toEqual({ length: 7 })
        cb(null, data.subarray(pieceLength))
      },
    },
  }
  const request = { piecesRoot: piecesRoot!, baseLayer: 0, index: 2, length: 2, proofLayers: 1 }
  const reply = await hashResponse(source, request)
  expect(reply).toEqual(
    concat([sha256Data(data.subarray(pieceLength)), new Uint8Array(32), pieceSubtreeRoots[0]!])
  )
  expect(await hashResponse(source, { ...request, index: 1 })).toBeNull()
  expect(await hashResponse(source, { ...request, proofLayers: 2 })).toBeNull()
  await expect(hashResponse(source, { ...request, index: 0 })).rejects.toThrow('unavailable')
})
