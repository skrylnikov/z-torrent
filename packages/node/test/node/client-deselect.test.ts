import { MemoryChunkStore } from '@z-torrent/core/utils'
import { test, expect, vi } from 'vitest'
import type { Torrent } from '@z-torrent/core'
import { fixtures } from '@z-torrent/fixtures'

import type { Discovery } from '../../src/discovery/index.js'
import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS, PEER_LOCAL_TIMEOUT_MS } from '../common.js'

function setupClient({
  onTorrent,
  onIdle,
  addTorrentProps = {},
}: {
  onTorrent: (torrent: Torrent) => void
  onIdle: (torrent: Torrent) => void
  addTorrentProps?: Record<string, unknown>
}) {
  return new Promise<void>((resolve, reject) => {
    const client1 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
    client1.on('error', (err) => {
      throw err
    })
    client1.on('warning', (err) => {
      throw err
    })

    const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
    client2.on('error', (err) => {
      throw err
    })
    client2.on('warning', (err) => {
      throw err
    })

    const parsedTorrent = Object.assign({}, fixtures.leaves.parsedTorrent)

    client1.seed(
      fixtures.leaves.content,
      {
        name: 'Leaves of Grass by Walt Whitman.epub',
        announce: [],
        store: MemoryChunkStore,
      },
      () => {
        client2.add(parsedTorrent, { store: MemoryChunkStore, ...addTorrentProps }, (torrent) => {
          onTorrent(torrent)

          torrent.addPeer(`localhost:${client1.torrentPort}`)

          torrent.once('idle', () => {
            onIdle(torrent)

            Promise.all([
              new Promise<void>((res) =>
                client1.destroy((err?: Error | null) => {
                  if (err) reject(err)
                  res()
                })
              ),
              new Promise<void>((res) =>
                client2.destroy((err?: Error | null) => {
                  if (err) reject(err)
                  res()
                })
              ),
            ]).then(() => resolve(), reject)
          })
        })
      }
    )
  })
}

function assertRangesEqual(
  ranges: Array<{ from: number; to: number }>,
  expected: [number, number][]
) {
  expect(ranges.length).toBe(expected.length)
  const sorted = [...ranges].sort((a, b) => a.from - b.from)
  expected.sort((a, b) => a[0] - b[0])

  for (let i = 0; i < expected.length; i++) {
    const actualRange = [sorted[i]!.from, sorted[i]!.to]
    const expectedRange = expected[i]
    expect(actualRange).toEqual(expectedRange)
  }
}

test('client.select: whole torrent', { timeout: PEER_LOCAL_TIMEOUT_MS }, async () => {
  await setupClient({
    onTorrent: (torrent) => {
      torrent.select(0, torrent.pieces.length - 1)
    },
    onIdle: (torrent) => {
      expect(torrent.pieces.filter((a) => a === null).length).toBe(torrent.pieces.length)
    },
  })
})

test('client.select: partial torrent', { timeout: PEER_LOCAL_TIMEOUT_MS }, async () => {
  let lastPieceIndex: number
  await setupClient({
    onTorrent: (torrent) => {
      lastPieceIndex = Math.floor((torrent.pieces.length - 1) / 2)
      torrent.deselect(0, torrent.pieces.length - 1)
      torrent.select(0, lastPieceIndex)
    },
    onIdle: (torrent) => {
      expect(torrent.pieces.filter((a) => a === null).length).toBe(lastPieceIndex! + 1)
    },
  })
})

test('client.deselect: whole torrent', { timeout: PEER_LOCAL_TIMEOUT_MS }, async () => {
  await setupClient({
    onTorrent: (torrent) => {
      torrent.deselect(0, torrent.pieces.length - 1)
    },
    onIdle: (torrent) => {
      expect(torrent.pieces.filter((a) => a === null).length).toBe(0)
    },
  })
})

test(
  'client.deselect: whole torrent - start as deselected',
  { timeout: PEER_LOCAL_TIMEOUT_MS },
  async () => {
    await setupClient({
      onTorrent: () => {},
      addTorrentProps: { deselect: true },
      onIdle: (torrent) => {
        expect(torrent.pieces.filter((a) => a === null).length).toBe(0)
      },
    })
  }
)

for (const half of ['first', 'second'] as const) {
  test(
    `client.deselect: partial torrent - ${half} half deselected`,
    { timeout: PEER_LOCAL_TIMEOUT_MS },
    async () => {
      await setupClient({
        onTorrent: (torrent) => {
          const middle = Math.floor(torrent.pieces.length / 2)
          const last = torrent.pieces.length - 1
          if (half === 'first') torrent.deselect(0, middle)
          else torrent.deselect(middle, last)
        },
        onIdle: (torrent) => {
          const middle = Math.floor(torrent.pieces.length / 2)
          torrent.pieces.forEach((piece, index) => {
            const wanted = half === 'first' ? index > middle : index < middle
            expect(piece === null).toBe(wanted)
          })
        },
      })
    }
  )
}

test(
  'client.deselect: multiple overlapping ranges',
  { timeout: PEER_LOCAL_TIMEOUT_MS },
  async () => {
    await setupClient({
      addTorrentProps: { deselect: true },
      onTorrent: (torrent) => {
        torrent.select(3, 10)
        torrent.select(5, 12)
        torrent.select(12, 18)
        torrent.select(15, 22)
        torrent.select(0, 4)
        const ranges1 = torrent.getPieceSelectionRanges()
        expect(ranges1.length).toBe(1)
        assertRangesEqual(ranges1, [[0, 22]])

        torrent.deselect(4, 8)
        torrent.deselect(14, 17)
        torrent.deselect(20, 21)
        const ranges2 = torrent.getPieceSelectionRanges()
        expect(ranges2.length).toBe(4)
        assertRangesEqual(ranges2, [
          [0, 3],
          [9, 13],
          [18, 19],
          [22, 22],
        ])
      },
      onIdle: (torrent) => {
        expect(torrent.pieces.filter((a) => a === null).length).toBe(12)
      },
    })
  }
)

test(
  'BEP 21 and 54: withdraw and restore a selected piece',
  { timeout: PEER_LOCAL_TIMEOUT_MS },
  async () => {
    const seed = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
    const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, tracker: true, utp: false })
    try {
      const source = await new Promise<Torrent>((resolve) => {
        seed.seed(
          fixtures.leaves.content,
          {
            name: 'Leaves of Grass by Walt Whitman.epub',
            announce: [],
            store: MemoryChunkStore,
          },
          resolve
        )
      })
      const torrent = await new Promise<Torrent>((resolve) => {
        client.add(source.torrentFile!, { store: MemoryChunkStore, deselect: true }, resolve)
      })
      expect(torrent.partialSeed).toBe(false)
      torrent.select(0, 0)
      torrent.addPeer('127.0.0.1:' + seed.torrentPort)
      await vi.waitFor(() => {
        expect(source.wires[0]?.peerExtendedHandshake['upload_only']).toBe(1)
        expect(source.wires[0]?.peerPieces.get(0)).toBe(true)
      })
      expect(torrent.partialSeed).toBe(true)
      expect(torrent.done).toBe(false)
      const tracker = (torrent.discovery as Discovery).tracker!
      expect(tracker.getDefaultAnnounceOpts()).toMatchObject({
        event: 'paused',
        left: torrent.length - torrent.pieceLength,
      })
      const wire = source.wires[0]!
      const withdrawn = new Promise<number>((resolve) =>
        wire.lt_donthave!.once('donthave', resolve)
      )
      expect(() => torrent.invalidatePiece(-1)).toThrow(RangeError)
      torrent.invalidatePiece(0)
      torrent.invalidatePiece(0)
      expect(torrent.partialSeed).toBe(false)
      expect(tracker.getDefaultAnnounceOpts().event).toBeUndefined()
      expect(torrent.bitfield!.get(0)).toBe(false)
      expect(await withdrawn).toBe(0)
      await vi.waitFor(() => {
        expect(wire.peerPieces.get(0)).toBe(true)
        expect(torrent.partialSeed).toBe(true)
      })
      torrent.select(1, torrent.pieces.length - 1)
      expect(torrent.partialSeed).toBe(false)
      await vi.waitFor(() => {
        expect(wire.peerExtendedHandshake['upload_only']).toBe(0)
        expect(torrent.done).toBe(true)
      })
      torrent.invalidatePiece(0)
      expect(torrent.done).toBe(false)
      expect(torrent.files[0]!.done).toBe(false)
      await vi.waitFor(() => expect(torrent.done).toBe(true))

      torrent.deselect(0, 0)
      const legacyPeer = torrent.wires[0]!
      legacyPeer.peerExtendedMapping['lt_donthave'] = 0
      torrent.invalidatePiece(0)
      await vi.waitFor(() => expect(legacyPeer.destroyed).toBe(true))
      expect(torrent.partialSeed).toBe(true)
      expect(torrent.isSeeder).toBe(false)
    } finally {
      seed.destroy()
      client.destroy()
    }
  }
)
