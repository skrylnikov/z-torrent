import { expect, test, vi } from 'vitest'

import type { ChunkStore } from '../src/interfaces.js'
import { BufferedStore, MemoryChunkStore } from '../src/lib/chunk-store.js'
import { readChunks, writeChunks } from '../src/lib/store-iterator.js'
import { joinStreams } from '../src/utils/join-streams.js'

function read(store: ChunkStore, index: number, offset = 0): Promise<Uint8Array> {
  return new Promise((resolve, reject) => {
    store.get(index, { offset }, (err, data) => (err ? reject(err) : resolve(data!)))
  })
}

test('reads span files, empty blocks and a short final piece', async () => {
  const store = new MemoryChunkStore(3, { length: 7 })
  const stream = joinStreams([
    [Uint8Array.of(1, 2)],
    [new Uint8Array(), Uint8Array.of(3, 4, 5, 6, 7)],
  ])
  await writeChunks(store, stream, 3, 7)
  const result: number[] = []
  for await (const chunk of readChunks(store, 3, 2, 5)) result.push(...chunk)
  expect(result).toEqual([3, 4, 5, 6, 7])
  await expect(read(store, 3)).rejects.toMatchObject({ notFound: true })
  store.destroy()
  await expect(read(store, 0)).rejects.toThrow('closed')
})

test('coalesces reads, refreshes recent pieces and evicts the oldest', async () => {
  const raw = new MemoryChunkStore(2)
  for (let i = 0; i < 3; i++) raw.put(i, Uint8Array.of(i, 9))
  const get = vi.spyOn(raw, 'get')
  const store = new BufferedStore(raw, 2)
  expect(await Promise.all([read(store, 0), read(store, 0, 1)])).toEqual([
    Uint8Array.of(0, 9),
    Uint8Array.of(9),
  ])
  for (const i of [1, 0, 2, 0, 1]) await read(store, i)
  expect(get.mock.calls.map(([i]) => i)).toEqual([0, 1, 2, 1])
})

test('an old read cannot repopulate the cache after a write', async () => {
  const raw = new MemoryChunkStore(1)
  raw.put(0, Uint8Array.of(1))
  const store = new BufferedStore(raw, 1)
  const old = read(store, 0)
  store.put(0, Uint8Array.of(2), () => {})
  const pending = read(store, 0)
  expect(await old).toEqual(Uint8Array.of(1))
  expect(await pending).toEqual(Uint8Array.of(2))
  expect(await read(store, 0)).toEqual(Uint8Array.of(2))
})

test('failed pending writes are not cached even with caching disabled', async () => {
  let finish!: (err?: Error) => void
  const store = new BufferedStore(
    {
      get: (_index, _opts, cb) => cb(new Error('missing')),
      put: (_index, _data, cb) => {
        finish = cb
      },
      close: (cb) => cb(),
    },
    0
  )
  const done = vi.fn()
  store.put(0, Uint8Array.of(1, 2), done)
  expect(await read(store, 0, 1)).toEqual(Uint8Array.of(2))
  const error = new Error('disk full')
  finish(error)
  expect(done).toHaveBeenCalledWith(error)
  await expect(read(store, 0)).rejects.toThrow('missing')
})

test('truncated input cannot complete a torrent', async () => {
  const raw = new MemoryChunkStore(2, { length: 4 })
  await expect(writeChunks(raw, joinStreams([[Uint8Array.of(1, 2)]]), 2, 4)).rejects.toThrow(
    'Incomplete'
  )
})
