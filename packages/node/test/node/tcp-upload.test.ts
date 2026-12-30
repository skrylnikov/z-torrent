import { dirname } from 'node:path'
import { Duplex } from 'node:stream'
import { setImmediate } from 'node:timers/promises'

import { expect, onTestFinished, test, vi } from 'vitest'

import { Peer, type Torrent } from '@z-torrent/core'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { fixtures } from '@z-torrent/fixtures'
import Wire from '@z-torrent/core/protocol'

import { ZTorrent } from '../../dist/index.js'
import { waitForEvent, LOCAL_CLIENT_OPTIONS } from '../common.js'

async function seed(type: string, storeCacheSlots = 20): Promise<{ torrent: Torrent; wire: Wire }> {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  const torrent = client.add(fixtures.leaves.torrent!, {
    path: dirname(fixtures.leaves.contentPath!),
    storeCacheSlots,
  })
  const wire = new Wire(type)
  onTestFinished(async () => {
    wire.destroy()
    await new Promise<void>((resolve) => client.destroy(() => resolve()))
  })
  await waitForEvent(torrent, 'ready')
  torrent.handleWire(wire)
  await Promise.resolve()
  return { torrent, wire }
}

function request(wire: Wire, index: number, offset: number, length: number): Promise<Uint8Array> {
  return new Promise((resolve, reject) => {
    wire.emit('request', index, offset, length, (err: Error | null, data: Uint8Array | null) => {
      if (err) reject(err)
      else resolve(data!)
    })
  })
}

test('TCP upload reuses cached piece bytes for concurrent and repeated blocks', async () => {
  const { torrent, wire } = await seed('tcpIncoming')
  const [first, second] = await Promise.all([
    request(wire, 0, 0, 4096),
    request(wire, 0, 4096, 4096),
  ])
  expect(second.buffer).toBe(first.buffer)
  expect(second.byteOffset).toBe(first.byteOffset + 4096)
  expect(second).toEqual(new Uint8Array(fixtures.leaves.content!.subarray(4096, 8192)))
  expect((await request(wire, 0, 4096, 4096)).buffer).toBe(first.buffer)
  const last = torrent.pieces.length - 1
  await expect(request(wire, last, torrent.lastPieceLength - 1, 2)).rejects.toThrow('unavailable')
  await expect(request(wire, 0, -1, 4096)).rejects.toThrow('unavailable')
})

test.each(['v2', 'hybrid'] as const)(
  '%s bounds reads at the final partial block',
  async (protocolVersion) => {
    const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
    const wire = new Wire('tcpIncoming')
    onTestFinished(async () => {
      wire.destroy()
      await new Promise<void>((resolve) => client.destroy(resolve))
    })
    const block = 16384
    const torrent = client.seed(Buffer.alloc(3 * block + 17, 42), {
      name: 'tail.bin',
      store: MemoryChunkStore,
      protocolVersion,
      pieceLength: 2 * block,
      announce: [],
    })
    await waitForEvent(torrent, 'seed')
    torrent.handleWire(wire)
    await Promise.resolve()
    expect(torrent.lastPieceLength).toBe(block + 17)
    await expect(request(wire, 1, block, 17)).resolves.toEqual(new Uint8Array(17).fill(42))
    if (protocolVersion === 'v2') {
      const padded = await request(wire, 1, block, block)
      expect(padded).toEqual(new Uint8Array(block).fill(42, 0, 17))
    } else {
      await expect(request(wire, 1, block, block)).rejects.toThrow('unavailable')
    }
    await expect(request(wire, 1, block + 1, block)).rejects.toThrow('unavailable')
    await expect(request(wire, 1, block + 17, 1)).rejects.toThrow('unavailable')
  }
)

test.each([
  ['tcpOutgoing', 0, 4096],
  ['tcpIncoming', 20, 1],
  ['webrtc', 20, 4096],
] as const)('%s with %i cache slots reads a %i byte range', async (type, slots, length) => {
  const { torrent, wire } = await seed(type, slots)
  const get = vi.spyOn(torrent.store!, 'get')
  const block = await request(wire, 0, 17, length)
  expect(get).toHaveBeenCalledWith(0, { offset: 17, length }, expect.any(Function))
  expect(block).toEqual(new Uint8Array(fixtures.leaves.content!.subarray(17, 17 + length)))
})

test('TCP flushes the piece header and payload together and respects an existing cork', async () => {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  const peer = new Peer('test', 'tcpOutgoing')
  const writes: number[][] = []
  const socket = new Duplex({
    read() {},
    write(chunk: Uint8Array, _encoding, done) {
      writes.push([chunk.length])
      done()
    },
    writev(chunks: Array<{ chunk: Uint8Array; encoding: BufferEncoding }>, done) {
      writes.push(chunks.map(({ chunk }) => chunk.length))
      done()
    },
  })
  onTestFinished(async () => {
    peer.destroy()
    await new Promise<void>((resolve) => client.destroy(() => resolve()))
  })
  peer.conn = socket
  peer.throttleGroups = client.throttleGroups
  peer.wire = new Wire('tcpOutgoing')
  peer.setThrottlePipes()
  const block = new Uint8Array(16384)
  peer.wire.piece(0, 0, block)
  await setImmediate()
  expect(writes).toEqual([[13, block.length]])
  expect(socket.writableCorked).toBe(0)

  socket.cork()
  peer.wire.piece(1, 0, block)
  await setImmediate()
  expect(socket.writableCorked).toBe(1)
  expect(writes).toHaveLength(1)
  socket.uncork()
  expect(writes).toHaveLength(2)
})
