import { expect, test, vi } from 'vitest'

import Wire from '@z-torrent/core/protocol'

test.each([16384, 65536])(
  'a %i-byte block split over many reads grows in bounded steps',
  (size) => {
    const wire = new Wire()
    try {
      wire._parse(4, wire._onMessageLength)
      const message = new Uint8Array(size + 13)
      new DataView(message.buffer).setUint32(0, size + 9)
      message[4] = 7
      for (let i = 13; i < message.length; i++) message[i] = i % 251
      const piece = vi.fn()
      wire.on('piece', piece)
      const done = vi.fn()
      const buffers = new Set<ArrayBufferLike>()
      let offset = 0
      while (offset + 1024 < message.length) {
        wire._write(message.slice(offset, offset + 1024), done)
        buffers.add(wire._buffer[0]!.buffer)
        offset += 1024
      }
      expect(piece).not.toHaveBeenCalled()
      expect(buffers.size).toBeLessThanOrEqual(4)
      const tail = Uint8Array.of(...message.subarray(offset), 0, 0, 0, 5, 4, 0, 0, 0, 42)
      wire._write(tail, done)
      expect(piece).toHaveBeenCalledOnce()
      expect(piece.mock.calls[0]![2]).toEqual(message.subarray(13))
      expect(wire.peerPieces.get(42)).toBe(true)
      expect(wire._bufferSize).toBe(0)
      expect(done.mock.calls.every(([err]) => err === null)).toBe(true)
    } finally {
      wire.destroy()
    }
  }
)

test('a declared frame length does not reserve the entire message on the first fragments', () => {
  const wire = new Wire()
  try {
    wire._parse(4, wire._onMessageLength)
    const done = vi.fn()
    wire._write(Uint8Array.of(1, 0, 0, 0, 7), done)
    wire._write(Uint8Array.of(1), done)
    expect(wire._bufferSize).toBe(2)
    expect(wire._buffer[0]!.byteLength).toBeLessThanOrEqual(16 * 1024 + 9)
    expect(done.mock.calls).toEqual([[null], [null]])
  } finally {
    wire.destroy()
  }
})

test.each([2, 8, 14])('a frame split at byte %i leaves subsequent frames in place', (split) => {
  const wire = new Wire()
  try {
    wire._parse(4, wire._onMessageLength)
    const received: Uint8Array[] = []
    wire.on('piece', (_index: number, _offset: number, data: Uint8Array) => received.push(data))
    const first = Uint8Array.of(0, 0, 0, 11, 7, 0, 0, 0, 1, 0, 0, 0, 0, 42, 43)
    const second = Uint8Array.of(0, 0, 0, 10, 7, 0, 0, 0, 2, 0, 0, 0, 0, 44)
    const tail = Uint8Array.of(...first.subarray(split), ...second, 0, 0)
    const done = vi.fn()

    wire._write(first.subarray(0, split), done)
    expect(received).toHaveLength(0)
    wire._write(tail, done)
    expect(received).toEqual([Uint8Array.of(42, 43), Uint8Array.of(44)])
    expect(received[1]!.buffer).toBe(tail.buffer)
    wire._write(second.subarray(2), done)
    expect(received[2]).toEqual(Uint8Array.of(44))
    expect(done.mock.calls).toEqual([[null], [null], [null]])
  } finally {
    wire.destroy()
  }
})

test.each([4, 6, 7, 8, 9, 13, 16, 17, 20])(
  'rejects a truncated message with id %i',
  (id: number): void => {
    const wire = new Wire()
    const destroy = vi.spyOn(wire, 'destroy')
    wire._onMessage(Uint8Array.of(id))
    expect(destroy).toHaveBeenCalledOnce()
  }
)
