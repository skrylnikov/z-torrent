import { hash } from 'node:crypto'

import { setImmediate } from 'node:timers/promises'

import bencode from 'bencode'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { expect, onTestFinished, test, vi } from 'vitest'

import type { Torrent } from '@z-torrent/core'
import { fixtures } from '@z-torrent/fixtures'
import Wire from '@z-torrent/core/protocol'

import { ZTorrent } from '../../dist/index.js'
import { waitForEvent, LOCAL_CLIENT_OPTIONS } from '../common.js'

async function receiver(metadata: Uint8Array = fixtures.leaves.torrent!): Promise<Torrent> {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  const torrent = client.add(metadata, { store: MemoryChunkStore, deselect: true })
  onTestFinished(async () => {
    for (const wire of torrent.wires.splice(0)) wire.destroy()
    await new Promise<void>((resolve) => client.destroy(() => resolve()))
  })
  await waitForEvent(torrent, 'ready')
  return torrent
}

function repeatedPiece(data: Uint8Array, count: number): Uint8Array {
  const digest = hash('sha1', data, 'buffer')
  return bencode.encode({
    info: {
      name: 'repeated',
      length: data.length * count,
      'piece length': data.length,
      pieces: Buffer.concat(Array(count).fill(digest)),
    },
  })
}

function peer(torrent: Torrent, ...indices: number[]): Wire {
  const wire = new Wire()
  wire.peerChoking = false
  for (const index of indices) wire.peerPieces.set(index, true)
  torrent.wires.push(wire)
  return wire
}

test('filling the request queue visits a linear number of pieces', async () => {
  const torrent = await receiver()
  const indices = Array.from(torrent.pieces.keys())
  const wire = peer(torrent, ...indices)
  wire.downloadSpeed = () => torrent.length * 4
  const lookup = vi.spyOn(wire.peerPieces, 'get')
  torrent.select(0, indices.length - 1)
  expect(wire.requests.map((req) => req.piece)).toEqual(indices.reverse())
  expect(lookup.mock.calls.length).toBeLessThanOrEqual(2 * indices.length)
})

test('a later peer can fill holes skipped by the first peer', async () => {
  const torrent = await receiver()
  const first = peer(torrent, 0)
  torrent.select(0, 1)
  expect(first.requests.map((req) => req.piece)).toEqual([0])
  const second = peer(torrent, 1)
  torrent.critical(1, 1)
  expect(second.requests.map((req) => req.piece)).toEqual([1])
})

test('stream selection retries a cancelled request before advancing', async () => {
  const torrent = await receiver()
  const wire = peer(torrent, 0, 1)
  torrent.selectStreamPieces(0, 1)
  expect(wire.requests.map((req) => req.piece)).toEqual([0, 1])
  wire.cancel(0, 0, torrent.pieceLength)
  await Promise.resolve()
  expect(wire.requests.map((req) => req.piece)).toEqual([1, 0])
})

test('a corrupt piece becomes requestable again after the selection was exhausted', async () => {
  const torrent = await receiver()
  const wire = peer(torrent, 0)
  torrent.select(0, 0)
  const warning = waitForEvent(torrent, 'warning')
  wire._onPiece(0, 0, new Uint8Array(torrent.pieceLength))
  const [err] = await warning
  expect(err).toBeInstanceOf(Error)
  if (!(err instanceof Error)) throw err
  expect(err.message).toMatch(/failed verification/)
  await Promise.resolve()
  expect(wire.requests.map((req) => req.piece)).toEqual([0])
  const verified = waitForEvent(torrent, 'verified')
  wire._onPiece(0, 0, fixtures.leaves.content!.subarray(0, torrent.pieceLength))
  expect(await verified).toEqual([0])
})

test('completion and idle checks skip the verified prefix during streaming', async () => {
  const torrent = await receiver()
  const wire = peer(torrent, ...torrent.pieces.keys())
  wire.downloadSpeed = () => torrent.length * 4
  const idle = waitForEvent(torrent, 'idle')
  const done = waitForEvent(torrent, 'done')
  torrent.selectStreamPieces(0, torrent.pieces.length - 1)
  const reads = vi.spyOn(torrent.bitfield!, 'get')
  for (const index of torrent.pieces.keys()) {
    const offset = index * torrent.pieceLength
    const block = fixtures.leaves.content!.subarray(offset, offset + torrent.pieceLength)
    const verified = waitForEvent(torrent, 'verified')
    wire._onPiece(index, 0, block)
    await verified
  }
  await Promise.all([idle, done])
  expect(reads.mock.calls.length).toBeLessThan(10 * torrent.pieces.length)
})

test('a large piece is verified before storage and can be retried out of order', async () => {
  const data = new Uint8Array(256 * 1024).fill(42)
  const torrent = await receiver(repeatedPiece(data, 1))
  const wire = peer(torrent, 0)
  wire.downloadSpeed = () => data.length * 4
  const put = vi.spyOn(torrent.store!, 'put')
  torrent.select(0, 0)
  const send = (payload: Uint8Array): void => {
    for (let offset = payload.length - 16384; offset >= 0; offset -= 16384) {
      wire._onPiece(0, offset, payload.subarray(offset, offset + 16384))
    }
  }
  const warning = waitForEvent(torrent, 'warning')
  send(new Uint8Array(data.length))
  await warning
  await setImmediate()
  expect(put).not.toHaveBeenCalled()
  expect(wire.requests).toHaveLength(16)
  const done = waitForEvent(torrent, 'done')
  send(data)
  await done
  expect(put).toHaveBeenCalledTimes(1)
})
