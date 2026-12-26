import { expect, onTestFinished, test, vi } from 'vitest'

import Wire from '@z-torrent/core/protocol'

function unchokedWire(): Wire {
  const wire = new Wire()
  onTestFinished(() => {
    wire.destroy()
  })
  wire.peerChoking = false
  return wire
}

test('a late block does not scan earlier requests for unrelated pieces', () => {
  const wire = unchokedWire()
  for (let piece = 0; piece < 1024; piece++) wire.request(piece, 0, 1)
  let visits = 0
  wire.requests = new Proxy(wire.requests, {
    get(target, key, receiver): unknown {
      if (typeof key === 'string' && /^\d+$/.test(key)) visits++
      return Reflect.get(target, key, receiver)
    },
  })
  wire._onPiece(999, 0, Uint8Array.of(42))
  expect(wire.requests).toHaveLength(1023)
  expect(visits).toBeLessThan(10)
})

test('reordered blocks and duplicate requests keep the original callback order', () => {
  const wire = unchokedWire()
  const replies: number[] = []
  for (const [id, piece, offset] of [
    [0, 7, 0],
    [1, 2, 0],
    [2, 7, 8],
    [3, 7, 0],
  ] as const) {
    wire.request(piece, offset, 8, () => replies.push(id))
  }

  wire._onPiece(7, 0, new Uint8Array(4))
  expect(wire.requests).toHaveLength(4)
  for (const [piece, offset] of [
    [7, 0],
    [7, 8],
    [7, 0],
    [2, 0],
  ] as const) {
    wire._onPiece(piece, offset, new Uint8Array(8))
  }
  expect(replies).toEqual([0, 2, 3, 1])
  expect(wire.requests).toHaveLength(0)
})

test('cancellation, Fast rejection and timeout leave unrelated requests reachable', () => {
  const wire = unchokedWire()
  wire.hasFast = true
  const replies = Array.from({ length: 5 }, () => vi.fn())
  replies.forEach((reply, index) => wire.request(index, 0, 1, reply))
  wire._onTimeout()
  wire.cancel(2, 0, 1)
  wire._onReject(4, 0, 1)
  const data = Uint8Array.of(42)
  wire._onPiece(3, 0, data)
  wire._onPiece(1, 0, data)

  for (const id of [0, 2, 4]) expect(replies[id]).toHaveBeenCalledWith(expect.any(Error), null)
  for (const id of [1, 3]) expect(replies[id]).toHaveBeenCalledWith(null, data)
  expect(wire.requests).toHaveLength(0)
})

test('an extension can remove a request directly and move the tail into its slot', () => {
  const wire = unchokedWire()
  const reply = vi.fn()
  wire.request(0, 0, 1)
  wire.request(1, 0, 1, reply)
  // lt_donthave edits the public array before notifying the cancelled request.
  const removed = wire.requests[0]!
  wire.requests[0] = wire.requests.pop()!
  wire._callback(removed, new Error('peer sent donthave'), null)
  wire.request(2, 0, 1)
  wire._onPiece(1, 0, Uint8Array.of(42))
  expect(reply).toHaveBeenCalledOnce()
  expect(wire.requests.map((req) => req.piece)).toEqual([2])
})

test('a late reply after choke cannot consume a new request for another piece', () => {
  const wire = unchokedWire()
  const reply = vi.fn()
  wire.request(1, 0, 1)
  wire._onChoke()
  wire._onUnchoke()
  wire.request(2, 0, 1, reply)
  wire._onPiece(1, 0, Uint8Array.of(1))
  expect(reply).not.toHaveBeenCalled()
  wire._onPiece(2, 0, Uint8Array.of(2))
  expect(reply).toHaveBeenCalledOnce()
})
