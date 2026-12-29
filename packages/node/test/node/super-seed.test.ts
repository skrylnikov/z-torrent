import { randomBytes } from 'node:crypto'
import { setImmediate } from 'node:timers/promises'

import { expect, onTestFinished, test, vi } from 'vitest'

import type { Torrent } from '@z-torrent/core'
import Wire from '@z-torrent/core/protocol'
import { MemoryChunkStore } from '@z-torrent/core/utils'

import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS, waitForEvent } from '../common.js'

const pieceLength = 16384

function client(): ZTorrent {
  const instance = new ZTorrent({
    ...LOCAL_CLIENT_OPTIONS,
    tcpHost: '127.0.0.1',
    utp: false,
    utPex: false,
  })
  onTestFinished(() => new Promise<void>((resolve) => instance.destroy(resolve)))
  return instance
}

async function seed(owner: ZTorrent, pieces = 4, superSeed = true): Promise<Torrent> {
  const torrent = owner.seed(randomBytes(pieces * pieceLength), {
    name: 'initial.bin',
    pieceLength,
    superSeed,
    store: MemoryChunkStore,
    announce: [],
  })
  await waitForEvent(torrent, 'seed')
  return torrent
}

async function connect(torrent: Torrent, fast = true) {
  const wire = new Wire('tcpIncoming')
  wire.hasFast = fast
  const have = vi.spyOn(wire, 'have')
  const none = vi.spyOn(wire, 'haveNone')
  const all = vi.spyOn(wire, 'haveAll')
  const bitfield = vi.spyOn(wire, 'bitfield')
  torrent.handleWire(wire)
  await setImmediate()
  onTestFinished(() => {
    wire.destroy()
  })
  return { wire, have, none, all, bitfield }
}

test('BEP 16 offers distinct pieces and requires independent evidence before advancing', async () => {
  const torrent = await seed(client())
  expect(torrent.superSeed).toBe(true)
  const a = await connect(torrent)
  const b = await connect(torrent, false)
  expect(a.none).toHaveBeenCalledOnce()
  expect(a.all).not.toHaveBeenCalled()
  expect(b.bitfield).toHaveBeenCalledExactlyOnceWith(Uint8Array.of(0))
  a.wire._onHaveNone()
  b.wire._onBitField(Uint8Array.of(0))
  expect(a.have).toHaveBeenCalledExactlyOnceWith(0)
  expect(b.have).toHaveBeenCalledExactlyOnceWith(1)
  a.wire.unchoke()
  const reject = vi.spyOn(a.wire, 'reject')
  a.wire._onRequest(1, 0, 512)
  expect(reject).toHaveBeenCalledWith(1, 0, 512)
  a.wire._onRequest(0, 0, 512)
  a.wire._onHave(0)
  expect(a.have).toHaveBeenCalledOnce()
  b.wire._onHave(0)
  expect(a.have).toHaveBeenLastCalledWith(2)
  b.wire.unchoke()
  b.wire._onRequest(1, 0, 512)
  a.wire._onHave(1)
  expect(b.have).toHaveBeenCalledOnce()
  b.wire._onHave(1)
  expect(b.have).toHaveBeenLastCalledWith(3)
})

test('a late bitfield skips an existing piece and BEP 54 restores the active offer', async () => {
  const torrent = await seed(client())
  const { wire, have } = await connect(torrent)
  await vi.waitFor(() => expect(have).toHaveBeenCalledExactlyOnceWith(0))
  wire._onBitField(Uint8Array.of(0x80))
  expect(have).toHaveBeenLastCalledWith(1)
  wire.unchoke()
  wire._onRequest(1, 0, 512)
  wire._onHave(1)
  const reject = vi.spyOn(wire, 'reject')
  wire._onRequest(1, 512, 512)
  expect(reject).toHaveBeenCalledOnce()
  const ext = Object.keys(wire.extendedMapping).find(
    (key) => wire.extendedMapping[Number(key)] === 'lt_donthave'
  )
  wire._onExtended(Number(ext), Uint8Array.of(0, 0, 0, 1))
  wire._onRequest(1, 1024, 512)
  expect(reject).toHaveBeenCalledOnce()
  expect(have).toHaveBeenCalledTimes(2)
})

test('an abandoned reservation is offered to a waiting peer', async () => {
  const torrent = await seed(client(), 1)
  const a = await connect(torrent)
  const b = await connect(torrent)
  a.wire._onHaveNone()
  b.wire._onHaveNone()
  expect(b.have).not.toHaveBeenCalled()
  const closed = waitForEvent(a.wire, 'close')
  a.wire.destroy()
  await closed
  expect(b.have).toHaveBeenCalledExactlyOnceWith(0)
})

test('normal seeding, partial stores and disabled uploads', async () => {
  const source = client()
  const normal = await seed(source, 3, false)
  expect(normal.superSeed).toBe(false)
  expect((await connect(normal)).all).toHaveBeenCalledOnce()
  const receiver = client()
  expect(() => receiver.add(normal.torrentFile!, { superSeed: true, uploads: false })).toThrow(
    'requires uploads'
  )
  const partial = receiver.add(normal.torrentFile!, { store: MemoryChunkStore, superSeed: true })
  await waitForEvent(partial, 'ready')
  expect(partial.superSeed).toBe(false)
})

test('two TCP downloaders finish by exchanging pieces from an initial seed', async () => {
  const owner = client()
  const source = await seed(owner, 8)
  const first = client()
  const second = client()
  const a = first.add(source.torrentFile!, { store: MemoryChunkStore })
  const b = second.add(source.torrentFile!, { store: MemoryChunkStore })
  await Promise.all([waitForEvent(a, 'ready'), waitForEvent(b, 'ready')])
  const initial = Promise.all([waitForEvent(a, 'verified'), waitForEvent(b, 'verified')])
  a.addPeer('127.0.0.1:' + owner.torrentPort)
  b.addPeer('127.0.0.1:' + owner.torrentPort)
  const [left, right] = await initial
  expect(left[0]).not.toBe(right[0])
  const payload = (torrent: Torrent): number =>
    torrent.wires.reduce((sum, w) => sum + w.uploaded, 0)
  expect(payload(source)).toBe(2 * pieceLength)
  const done = Promise.all([waitForEvent(a, 'done'), waitForEvent(b, 'done')])
  a.addPeer('127.0.0.1:' + second.torrentPort)
  await done
  expect(payload(a)).toBeGreaterThan(0)
  expect(payload(b)).toBeGreaterThan(0)
  expect(payload(source)).toBeLessThan(2 * source.length)
})
