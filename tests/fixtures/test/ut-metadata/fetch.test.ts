import { fixtures } from '@z-torrent/fixtures'
import bencode from 'bencode'

import Protocol from '@z-torrent/core/protocol'
import { expect, test } from 'vitest'
import { createUtMetadata, UtMetadata } from '@z-torrent/core/ut-metadata'

const { leavesMetadata, sintel } = fixtures

const id1 = Uint8Array.from([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9])
const id2 = Uint8Array.from([1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0])

type Extensions = {
  extended: boolean
  dht: boolean
  fast: boolean
}

type WireWithEvents = Protocol & {
  pipe(destination: WireWithEvents): WireWithEvents
  on(
    event: 'handshake',
    cb: (infoHash: string, peerId: string, extensions: Extensions) => void
  ): void
  on(event: 'extended', cb: (ext: number | 'handshake') => void): void
  once(
    event: 'handshake',
    cb: (infoHash: string, peerId: string, extensions: Extensions) => void
  ): void
}

test('fetch()', () =>
  new Promise<void>((done) => {
    const wire1 = new Protocol() as WireWithEvents
    const wire2 = new Protocol() as WireWithEvents
    wire1.pipe(wire2).pipe(wire1)

    wire1.use(createUtMetadata(leavesMetadata.torrent))
    wire2.use(createUtMetadata())

    const utMetadata2 = wire2['ut_metadata'] as UtMetadata
    utMetadata2.fetch()

    utMetadata2.on('metadata', (metadata: Uint8Array) => {
      const info = bencode.decode(leavesMetadata.torrent!) as { info: unknown }
      const expected = Uint8Array.from(
        bencode.encode({
          info: info.info,
        })
      )
      expect(metadata).toEqual(expected)
      done()
    })

    wire2.on('handshake', (_infoHash: string, _peerId: string, _extensions: Extensions) => {
      wire2.handshake(leavesMetadata.parsedTorrent!.infoHash!, id2)
    })

    wire1.handshake(leavesMetadata.parsedTorrent!.infoHash!, id1)
  }))

test('fetch() from peer without metadata', () =>
  new Promise<void>((done) => {
    expect.assertions(2)

    const wire1 = new Protocol() as WireWithEvents
    const wire2 = new Protocol() as WireWithEvents
    wire1.pipe(wire2).pipe(wire1)

    wire1.use(createUtMetadata())
    wire2.use(createUtMetadata())

    const utMetadata2 = wire2['ut_metadata'] as UtMetadata
    utMetadata2.fetch()

    utMetadata2.on('metadata', () => {
      throw new Error('No "metadata" event should fire')
    })

    utMetadata2.on('warning', () => {
      expect(true).toBe(true)
    })

    wire2.on('handshake', () => {
      wire2.handshake(leavesMetadata.parsedTorrent!.infoHash!, id2)
    })

    wire2.on('extended', (ext: number | 'handshake') => {
      if (ext === 'handshake') {
        expect(true).toBe(true)
        done()
      } else if (wire2.extendedMapping[ext] === 'ut_metadata') {
        throw new Error('should not get extended ut_metadata message')
      } else {
        throw new Error('unexpected handshake type')
      }
    })

    wire1.handshake(leavesMetadata.parsedTorrent!.infoHash!, id1)
  }))

test('fetch when peer gets metadata later (setMetadata)', () =>
  new Promise<void>((done, reject) => {
    const wire1 = new Protocol() as WireWithEvents
    const wire2 = new Protocol() as WireWithEvents

    wire1.pipe(wire2).pipe(wire1)

    wire1.use(createUtMetadata())

    queueMicrotask(() => {
      const utMetadata1 = wire1['ut_metadata'] as UtMetadata
      utMetadata1
        .setMetadata(leavesMetadata.torrent!)
        .then(() => {
          wire2.use(createUtMetadata())
          const utMetadata2 = wire2['ut_metadata'] as UtMetadata
          utMetadata2.fetch()

          utMetadata2.on('metadata', (metadata: Uint8Array) => {
            const info = bencode.decode(leavesMetadata.torrent!) as { info: unknown }
            const expected = Uint8Array.from(
              bencode.encode({
                info: info.info,
              })
            )
            expect(metadata).toEqual(expected)
            done()
          })

          wire2.on('handshake', () => {
            wire2.handshake(leavesMetadata.parsedTorrent!.infoHash!, id2)
          })

          wire1.handshake(leavesMetadata.parsedTorrent!.infoHash!, id1)
        })
        .catch(reject)
    })
  }))

test('fetch() large torrent', () =>
  new Promise<void>((done) => {
    const wire1 = new Protocol() as WireWithEvents
    const wire2 = new Protocol() as WireWithEvents
    wire1.pipe(wire2).pipe(wire1)

    wire1.use(createUtMetadata(sintel.torrent))
    wire2.use(createUtMetadata())

    const utMetadata2 = wire2['ut_metadata'] as UtMetadata
    utMetadata2.fetch()

    utMetadata2.on('metadata', (metadata: Uint8Array) => {
      const info = bencode.decode(sintel.torrent!) as { info: unknown }
      const expected = Uint8Array.from(
        bencode.encode({
          info: info.info,
        })
      )
      expect(metadata).toEqual(expected)
      done()
    })

    wire2.on('handshake', () => {
      wire2.handshake(sintel.parsedTorrent!.infoHash!, id2)
    })

    wire1.handshake(sintel.parsedTorrent!.infoHash!, id1)
  }))

test('discard invalid metadata', () =>
  new Promise<void>((done) => {
    expect.assertions(1)

    const wire1 = new Protocol() as WireWithEvents
    const wire2 = new Protocol() as WireWithEvents
    wire1.pipe(wire2).pipe(wire1)

    const invalidMetadata = Uint8Array.from(leavesMetadata.torrent!).slice()
    invalidMetadata[55] = 65

    wire1.use(createUtMetadata(invalidMetadata))
    wire2.use(createUtMetadata())

    const utMetadata2 = wire2['ut_metadata'] as UtMetadata
    utMetadata2.fetch()

    utMetadata2.on('metadata', () => {
      throw new Error('No "metadata" event should fire')
    })

    utMetadata2.on('warning', () => {
      expect(true).toBe(true)
      done()
    })

    wire2.on('handshake', () => {
      wire2.handshake(leavesMetadata.parsedTorrent!.infoHash!, id2)
    })

    wire1.handshake(leavesMetadata.parsedTorrent!.infoHash!, id1)
  }))

for (const fixture of [sintel, leavesMetadata]) {
  const size = fixture === sintel ? 'multi-piece' : 'single-piece'
  test(`stop receiving data after cancel (${size})`, async () => {
    const wire1 = new Protocol() as WireWithEvents
    const wire2 = new Protocol() as WireWithEvents
    wire1.pipe(wire2)
    wire2.pipe(wire1)
    wire1.use(createUtMetadata(fixture.torrent))
    wire2.use(createUtMetadata())

    const receiver = wire2['ut_metadata'] as UtMetadata
    const sender = wire1['ut_metadata'] as UtMetadata
    let received = false
    receiver.on('metadata', () => {
      received = true
    })
    const infoHash = fixture.parsedTorrent!.infoHash!
    wire2.once('handshake', () => {
      wire2.handshake(infoHash, id2)
      receiver.fetch()
    })

    try {
      const expectedPieces = Math.ceil(sender.metadata!.length / (16 * 1024))
      expect(expectedPieces > 1).toBe(fixture === sintel)
      await new Promise<void>((resolve) => {
        let pieces = 0
        wire2.on('extended', (ext: number | 'handshake') => {
          if (ext === 'handshake' || wire2.extendedMapping[ext] !== 'ut_metadata') return
          if (++pieces === 1) receiver.cancel()
          if (pieces === expectedPieces) setImmediate(resolve)
        })
        wire1.handshake(infoHash, id1)
      })
      expect(received).toBe(false)
    } finally {
      wire1.destroy()
      wire2.destroy()
    }
  })
}
