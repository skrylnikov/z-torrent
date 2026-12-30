import { arr2hex, concat } from 'uint8-util'
import { expect, test } from 'vitest'

import { BEP52_BLOCK_SIZE, buildFileV2Merkle, sha256Data } from '@z-torrent/core/merkle-tree'

import { BitField } from '../src/protocol/bitfield.js'
import Wire, { type HashWirePayload } from '../src/protocol/index.js'
import { fetchPieceLayers, hashResponse } from '../src/lib/hash-exchange.js'

test('v2 magnet pipelines bounded ranges and assembles out-of-order replies without padding', async () => {
  const wire = new Wire()
  const requests: HashWirePayload[] = []
  wire.hashRequest = (piecesRoot, baseLayer, index, length, proofLayers): void => {
    requests.push({ piecesRoot, baseLayer, index, length, proofLayers })
  }
  const piecesRoot = new Uint8Array(32)
  const key = arr2hex(piecesRoot)
  const count = 8 * 512 + 1
  const result = fetchPieceLayers(wire, {
    pieceLength: BEP52_BLOCK_SIZE,
    v2FileLayout: [
      {
        piecesRoot,
        piecesRootHex: key,
        length: count * BEP52_BLOCK_SIZE,
        path: ['a'],
        displayPath: 'a',
        byteOffset: 0,
        startPiece: 0,
        endPiece: count - 1,
      },
    ],
  })
  expect(requests).toHaveLength(8)
  for (const request of requests.splice(0).reverse()) {
    wire.emit('hashes', request, new Uint8Array(request.length * 32).fill(request.index / 512))
  }
  await new Promise<void>((resolve) => setTimeout(resolve, 0))
  expect(requests).toHaveLength(1)
  expect(requests[0]).toMatchObject({ index: count - 1, length: 2 })
  wire.emit('hashes', requests[0]!, new Uint8Array(64).fill(8))
  const layer = (await result)[key]!
  expect(layer).toHaveLength(count * 32)
  for (let i = 0; i <= 8; i++) expect(layer[i * 512 * 32]).toBe(i)
  wire.destroy()
})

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
