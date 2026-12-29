import type { ChunkStore } from '../interfaces.js'
import { pieceBlocks } from '../utils/join-streams.js'

export async function* readChunks(
  store: Pick<ChunkStore, 'get'> | null,
  size: number,
  start: number,
  remaining: number
): AsyncGenerator<Uint8Array> {
  if (!store) throw new Error('Missing torrent store')
  if (!Number.isSafeInteger(size) || size <= 0) throw new Error('Invalid piece length')
  while (remaining > 0) {
    const offset = start % size
    const length = Math.min(remaining, size - offset)
    yield new Promise<Uint8Array>((resolve, reject) => {
      store.get(Math.floor(start / size), { offset, length }, (err, data) => {
        if (err) return reject(err)
        if (!data || data.length !== length) return reject(new Error('Incomplete chunk read'))
        resolve(data)
      })
    })
    start += length
    remaining -= length
  }
}

const MAX_PENDING_WRITES = 16

export async function writeChunks(
  store: ChunkStore | null,
  stream: AsyncIterable<Uint8Array>,
  size: number,
  length: number
): Promise<void> {
  if (!store) throw new Error('Missing torrent store')
  const pending = new Set<Promise<void>>()
  let failure: Error | undefined
  let index = 0
  let written = 0
  try {
    for await (const data of pieceBlocks(stream, size)) {
      if (failure) break
      if (data.length !== Math.min(size, length - written))
        throw new Error('Invalid torrent data length')
      written += data.length
      const task = new Promise<void>((resolve, reject) => {
        store.put(index++, data, (err) => (err ? reject(err) : resolve()))
      })
        .catch((err: unknown) => {
          failure ??= err instanceof Error ? err : new Error(String(err))
        })
        .finally(() => pending.delete(task))
      pending.add(task)
      if (pending.size >= MAX_PENDING_WRITES) await Promise.race(pending)
    }
  } finally {
    await Promise.all(pending)
  }
  if (failure) throw failure
  if (written !== length) throw new Error('Incomplete torrent data')
}
