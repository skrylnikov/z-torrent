import { test, expect, vi } from 'vitest'

import { File } from '../src/lib/file.js'
import type { TorrentForFile } from '../src/lib/types.js'

function createStore() {
  const data = new Uint8Array([1, 2, 3, 4])

  return {
    chunkLength: data.byteLength,
    get(
      _index: number,
      opts: { offset?: number; length?: number },
      cb: (err: Error | null, chunk?: Uint8Array) => void
    ): void {
      const offset = opts.offset ?? 0
      const length = opts.length ?? data.byteLength - offset
      cb(null, data.subarray(offset, offset + length))
    },
    put(
      _index: number,
      _chunk: Uint8Array,
      _opts: Record<string, unknown>,
      cb: (err?: Error) => void
    ): void {
      cb()
    },
    close(cb: () => void): void {
      cb()
    },
  }
}

function createTorrent() {
  return {
    pieceLength: 4,
    lastPieceLength: 4,
    length: 4,
    bitfield: null,
    store: createStore(),
    destroyed: false,
    wires: [],
    client: { peerId: 'peer-id', httpServer: null },
    select() {},
    deselect() {},
    selectStreamPieces() {},
    deselectStreamPieces() {},
    critical() {},
    on() {},
    removeListener() {},
    emit() {
      return false
    },
  } as unknown as TorrentForFile
}

test('done files return an async iterable directly', () => {
  const file = new File(createTorrent(), {
    name: 'done.bin',
    path: 'done.bin',
    length: 4,
    offset: 0,
  })
  file.done = true

  const iterable = file[Symbol.asyncIterator]()

  expect(iterable).not.toHaveProperty('then')
  expect(typeof iterable[Symbol.asyncIterator]).toBe('function')
})

test('done files still create a stream', () => {
  const file = new File(createTorrent(), {
    name: 'done.bin',
    path: 'done.bin',
    length: 4,
    offset: 0,
  })
  file.done = true

  expect(file.stream()).toBeInstanceOf(ReadableStream)
})

test.each([undefined, 4])(
  'a range probe expands after two pieces at rate %s',
  async (playbackBps) => {
    const torrent = createTorrent()
    Object.assign(torrent, { playbackBps, bitfield: { get: () => true } })
    const selected = vi.spyOn(torrent, 'selectStreamPieces')
    const file = new File(torrent, { name: 'a.ogg', path: 'a.ogg', length: 400, offset: 1 })
    const reader = file[Symbol.asyncIterator]({ start: 5, probe: true })[Symbol.asyncIterator]()
    expect((await reader.next()).value).toEqual(new Uint8Array([3, 4]))
    await reader.next()
    expect(selected.mock.calls).toEqual([
      [1, 1, !!playbackBps],
      [2, 2, !!playbackBps],
    ])
    await reader.next()
    expect(selected.mock.calls.slice(2)).toEqual(
      playbackBps
        ? [
            [3, 12, true],
            [13, 62],
          ]
        : [[3, 100, false]]
    )
    await reader.return?.()
  }
)

test('cancelling a speculative pull does not reserve the next piece', async () => {
  const torrent = createTorrent()
  Object.assign(torrent, { bitfield: { get: (i: number) => i === 0 } })
  const selected = vi.spyOn(torrent, 'selectStreamPieces')
  const file = new File(torrent, { name: 'a.ogg', path: 'a.ogg', length: 16, offset: 0 })
  const reader = file[Symbol.asyncIterator]({ probe: true })[Symbol.asyncIterator]()
  await reader.next()
  const pending = reader.next()
  await reader.return?.()
  expect((await pending).done).toBe(true)
  expect(selected).toHaveBeenCalledExactlyOnceWith(0, 0, false)
})

test('closing a range releases a pending verification listener immediately', async () => {
  const torrent = createTorrent()
  const remove = vi.spyOn(torrent, 'removeListener')
  const file = new File(torrent, { name: 'a.ogg', path: 'a.ogg', length: 16, offset: 0 })
  const reader = file[Symbol.asyncIterator]({ probe: true })[Symbol.asyncIterator]()
  const pending = reader.next()
  await reader.return?.()
  expect((await pending).done).toBe(true)
  expect(remove).toHaveBeenCalledWith('verified', expect.any(Function))
})

test('a two-piece tail probe requests its final piece immediately', async () => {
  const torrent = createTorrent()
  Object.assign(torrent, { bitfield: { get: (i: number) => i === 2 } })
  const selected = vi.spyOn(torrent, 'selectStreamPieces')
  const file = new File(torrent, { name: 'a.ogg', path: 'a.ogg', length: 16, offset: 0 })
  const reader = file[Symbol.asyncIterator]({ start: 8, probe: true })[Symbol.asyncIterator]()
  await reader.next()
  const pending = reader.next()
  expect(selected).toHaveBeenLastCalledWith(3, 3, false)
  await reader.return?.()
  expect((await pending).done).toBe(true)
})

test('playback windows follow the reader and release both ranges on seek', async () => {
  const ranges: string[] = []
  const torrent = createTorrent()
  Object.assign(torrent, { playbackBps: 4, bitfield: { get: () => true } })
  torrent.selectStreamPieces = (start, end, near) => {
    ranges.push(`${start}-${end}-${!!near}`)
  }
  torrent.deselectStreamPieces = (start, end) => {
    ranges.push(`remove ${start}-${end}`)
  }
  const file = new File(torrent, { name: 'video', path: 'video', length: 400, offset: 0 })
  const reader = file[Symbol.asyncIterator]({ start: 5 })[Symbol.asyncIterator]()
  await reader.next()
  await reader.next()
  await reader.return?.()
  expect(ranges).toEqual([
    '1-11-true',
    '12-61-false',
    'remove 1-11',
    'remove 12-61',
    '2-11-true',
    '12-61-false',
    'remove 2-11',
    'remove 12-61',
  ])
})
