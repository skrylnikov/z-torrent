import { arr2hex, concat, equal } from 'uint8-util'

import {
  BEP52_BLOCK_SIZE,
  buildMerkleLayers,
  padPieceRoot,
  sha256Data,
} from '../merkle-tree/index.js'
import type { Instance } from '../parse/index.js'
import type Wire from '../protocol/index.js'
import type { HashWirePayload } from '../protocol/index.js'
import type { TorrentWire } from './types.js'

const MAX_HASHES = 512
const HASH_WINDOW = 8

function requestRange(wire: Wire, request: HashWirePayload): Promise<Uint8Array> {
  const { piecesRoot, baseLayer, index, length, proofLayers } = request
  return new Promise((resolve, reject) => {
    const timer = setTimeout(fail, 10000)
    function cleanup(): void {
      clearTimeout(timer)
      wire.removeListener('close', fail)
      wire.removeListener('hash_reject', receive)
      wire.removeListener('hashes', receive)
    }
    function fail(): void {
      cleanup()
      reject(new Error('Peer did not supply the requested v2 hashes'))
    }
    function receive(...args: unknown[]): void {
      const [response, data] = args as [HashWirePayload, Uint8Array?]
      if (
        !equal(response.piecesRoot, piecesRoot) ||
        response.baseLayer !== baseLayer ||
        index !== response.index ||
        length !== response.length ||
        proofLayers !== response.proofLayers
      )
        return
      cleanup()
      if (!data || data.length !== length * 32) return fail()
      resolve(data)
    }
    wire.once('close', fail)
    wire.on('hash_reject', receive)
    wire.on('hashes', receive)
    try {
      wire.hashRequest(piecesRoot, baseLayer, index, length, proofLayers)
    } catch (error) {
      cleanup()
      reject(error)
    }
  })
}

/** Fetch whole piece layers. The metainfo parser verifies them against the file roots. */
export async function fetchPieceLayers(
  wire: Wire,
  parsed: Instance
): Promise<Record<string, Uint8Array>> {
  const layers: Record<string, Uint8Array> = {}
  const pieceLength = parsed.pieceLength!
  const baseLayer = Math.log2(pieceLength / BEP52_BLOCK_SIZE)
  for (const file of parsed.v2FileLayout!) {
    if (file.length <= pieceLength) continue
    const key = file.piecesRootHex
    if (!key || !file.piecesRoot) throw new Error('Missing v2 pieces root')
    if (layers[key]) continue
    const count = Math.ceil(file.length / pieceLength)
    const chunks: Uint8Array[] = []
    const pending: Promise<Uint8Array>[] = []
    for (let index = 0; index < count; index += MAX_HASHES) {
      const length = Math.max(2, 2 ** Math.ceil(Math.log2(Math.min(MAX_HASHES, count - index))))
      pending.push(
        requestRange(wire, {
          piecesRoot: file.piecesRoot,
          baseLayer,
          index,
          length,
          proofLayers: 0,
        })
      )
      if (pending.length === HASH_WINDOW || index + MAX_HASHES >= count) {
        chunks.push(...(await Promise.all(pending)))
        pending.length = 0
      }
    }
    layers[key] = concat(chunks).subarray(0, count * 32)
  }
  return layers
}

type HashSource = Pick<TorrentWire, 'pieceLength' | 'bitfield' | 'store'> &
  Pick<Instance, 'pieceLayersByRootHex' | 'v2FileLayout'>

/** Resolve aligned BEP 52 piece and leaf ranges, including the uncles needed for a proof. */
export async function hashResponse(
  source: HashSource,
  request: HashWirePayload
): Promise<Uint8Array | null> {
  const { piecesRoot, baseLayer, index, length, proofLayers } = request
  const root = arr2hex(piecesRoot)
  const file = source.v2FileLayout?.find((f) => f.piecesRootHex === root)
  const blocksPerPiece = source.pieceLength / BEP52_BLOCK_SIZE
  const pieceLevel = Math.log2(blocksPerPiece)
  if (
    !file ||
    (baseLayer !== 0 && baseLayer !== pieceLevel) ||
    length < 2 ||
    length > MAX_HASHES ||
    !Number.isInteger(Math.log2(length)) ||
    index < 0 ||
    index % length !== 0 ||
    proofLayers < 0
  )
    return null

  const blocks = Math.ceil(file.length / BEP52_BLOCK_SIZE)
  const height = Math.ceil(Math.log2(blocks)) - baseLayer
  if (index * 2 ** baseLayer >= blocks || index + length > 2 ** height || proofLayers >= height)
    return null

  const pieces = source.pieceLayersByRootHex?.[root]
  let pieceTree: Uint8Array[][] | undefined
  let currentPiece = -1
  let blockTree: Uint8Array[][] = []
  function requireNode(value: Uint8Array | undefined): Uint8Array {
    if (!value) throw new Error('Missing v2 hash tree node')
    return value
  }
  async function node(level: number, position: number): Promise<Uint8Array> {
    const start = position * 2 ** level
    if (start >= blocks) return padPieceRoot(2 ** level)
    if (level >= pieceLevel && pieces) {
      if (level === pieceLevel) return requireNode(pieces[position])
      if (!pieceTree) {
        const padded = pieces.slice()
        const pad = padPieceRoot(blocksPerPiece)
        while (padded.length < 2 ** Math.ceil(Math.log2(pieces.length))) padded.push(pad)
        pieceTree = buildMerkleLayers(padded)
      }
      return requireNode(pieceTree[level - pieceLevel]?.[position])
    }
    const localPiece = Math.floor(start / blocksPerPiece)
    if (localPiece !== currentPiece) {
      const globalPiece = file!.startPiece + localPiece
      if (!source.bitfield?.get(globalPiece) || !source.store) throw new Error('Piece unavailable')
      const size = Math.min(file!.length - localPiece * source.pieceLength, source.pieceLength)
      const data = await new Promise<Uint8Array>((resolve, reject) => {
        source.store!.get(globalPiece, { length: size }, (err, buf) => {
          if (err || buf?.length !== size) reject(err ?? new Error('Incomplete v2 piece'))
          else resolve(buf)
        })
      })
      const leaves = []
      for (let i = 0; i < data.length; i += BEP52_BLOCK_SIZE)
        leaves.push(sha256Data(data.subarray(i, i + BEP52_BLOCK_SIZE)))
      if (pieces) while (leaves.length < blocksPerPiece) leaves.push(new Uint8Array(32))
      blockTree = buildMerkleLayers(leaves)
      currentPiece = localPiece
    }
    return requireNode(blockTree[level]?.[(start % blocksPerPiece) / 2 ** level])
  }

  const result = []
  for (let i = 0; i < length; i++) result.push(await node(baseLayer, index + i))
  for (let level = Math.log2(length); level <= proofLayers; level++) {
    result.push(await node(baseLayer + level, Math.floor(index / 2 ** level) ^ 1))
  }
  return concat(result)
}
