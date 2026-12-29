import type { ChunkStore } from '../interfaces.js'

type Range = Parameters<ChunkStore['get']>[1]
type ReadCallback = Parameters<ChunkStore['get']>[2]

function readRange(
  data: Uint8Array,
  { offset = 0, length = data.length - offset }: Range
): Uint8Array {
  return offset === 0 && length === data.length ? data : data.slice(offset, offset + length)
}

/** In-memory piece storage for ephemeral torrents. */
export class MemoryChunkStore implements ChunkStore {
  readonly chunkLength: number
  readonly length: number
  readonly #chunks = new Map<number, Uint8Array>()
  #closed = false

  constructor(chunkLength: number, opts: { length?: number } = {}) {
    if (!Number.isSafeInteger(chunkLength) || chunkLength <= 0)
      throw new Error('Invalid chunk length')
    this.chunkLength = chunkLength
    this.length = opts.length ?? Infinity
  }

  get(index: number, opts: Range | ReadCallback, cb: ReadCallback = () => {}): void {
    if (typeof opts === 'function') return this.get(index, {}, opts)
    const data = this.#chunks.get(index)
    const closed = this.#closed
    queueMicrotask(() => {
      if (closed) return cb(new Error('Storage is closed'))
      if (!data) return cb(Object.assign(new Error('Chunk not found'), { notFound: true }))
      cb(null, readRange(data, opts))
    })
  }

  put(index: number, data: Uint8Array, cb: (err?: Error) => void = () => {}): void {
    if (this.#closed) return queueMicrotask(() => cb(new Error('Storage is closed')))
    const size = Math.min(this.chunkLength, this.length - index * this.chunkLength)
    if (!Number.isSafeInteger(index) || index < 0 || size <= 0 || data.length !== size) {
      return queueMicrotask(() => cb(new Error('Invalid chunk index or length')))
    }
    this.#chunks.set(index, data)
    queueMicrotask(cb)
  }

  close(cb: () => void = () => {}): void {
    this.#closed = true
    this.#chunks.clear()
    queueMicrotask(cb)
  }

  destroy(cb?: () => void): void {
    this.close(cb)
  }
}

/** Serve pending writes immediately and share whole-piece reads across block requests. */
export class BufferedStore implements ChunkStore {
  readonly #store: ChunkStore
  readonly #max: number
  readonly #cache = new Map<number, Uint8Array>()
  readonly #reads = new Map<number, ReadCallback[]>()
  readonly #writes = new Map<number, Uint8Array>()
  #closed = false

  readonly chunkLength: number | undefined

  constructor(store: ChunkStore & { chunkLength?: number }, max: number) {
    this.chunkLength = store.chunkLength
    this.#store = store
    this.#max = Math.max(0, max)
  }

  get(index: number, opts: Range | ReadCallback, cb: ReadCallback = () => {}): void {
    if (typeof opts === 'function') return this.get(index, {}, opts)
    if (this.#closed) return queueMicrotask(() => cb(new Error('Storage is closed')))
    const pending = this.#writes.get(index)
    if (pending) return queueMicrotask(() => cb(null, readRange(pending, opts)))
    if (!this.#max) return this.#store.get(index, opts, cb)
    const cached = this.#cache.get(index)
    if (cached) {
      this.#cache.delete(index)
      this.#cache.set(index, cached)
      return queueMicrotask(() => cb(null, readRange(cached, opts)))
    }

    const read: ReadCallback = (err, data) => cb(err, data && readRange(data, opts))
    const waiting = this.#reads.get(index)
    if (waiting) {
      waiting.push(read)
      return
    }
    const readers = [read]
    this.#reads.set(index, readers)
    try {
      this.#store.get(index, {}, (err, data) => {
        // A newer put or close invalidates this read, even if it finishes first.
        if (this.#reads.get(index) === readers) {
          this.#reads.delete(index)
          if (!err && data) {
            this.#cache.set(index, data)
            if (this.#cache.size > this.#max) this.#cache.delete(this.#cache.keys().next().value!)
          }
        }
        for (const reader of readers) reader(err, data)
      })
    } catch (error) {
      this.#reads.delete(index)
      throw error
    }
  }

  put(index: number, data: Uint8Array, cb: (err?: Error) => void = () => {}): void {
    if (this.#closed) return queueMicrotask(() => cb(new Error('Storage is closed')))
    this.#reads.delete(index)
    this.#cache.delete(index)
    this.#writes.set(index, data)
    try {
      this.#store.put(index, data, (err) => {
        if (this.#writes.get(index) === data) this.#writes.delete(index)
        cb(err)
      })
    } catch (error) {
      this.#writes.delete(index)
      throw error
    }
  }

  close(cb: (err?: Error) => void = () => {}, destroy = false): void {
    if (this.#closed) return queueMicrotask(cb)
    this.#closed = true
    this.#reads.clear()
    this.#writes.clear()
    this.#cache.clear()
    if (destroy && this.#store.destroy) this.#store.destroy(cb)
    else this.#store.close(cb)
  }

  destroy(cb?: (err?: Error) => void): void {
    this.close(cb, true)
  }
}
