/* oxlint-disable no-undef -- IndexedDB types are DOM globals (browser-only entry) */

const DB_NAME = 'z-torrent-chunks'
const STORE_NAME = 'chunks'
const DB_VERSION = 1

export interface IDBChunkStoreOpts {
  infoHash?: string
  dbName?: string
  /** Set by z-torrent core when constructing the default browser store */
  torrent?: { infoHash?: string }
}

function normalizeStoreOpts(opts: Record<string, unknown>): IDBChunkStoreOpts {
  const out: IDBChunkStoreOpts = {}
  if (typeof opts['infoHash'] === 'string') out.infoHash = opts['infoHash']
  if (typeof opts['dbName'] === 'string') out.dbName = opts['dbName']
  const t = opts['torrent']
  if (t && typeof t === 'object' && t !== null) {
    const ih = (t as { infoHash?: unknown }).infoHash
    if (typeof ih === 'string') out.torrent = { infoHash: ih }
  }
  return out
}

/** Browser chunk store — public API aligned with z-torrent-core `ChunkStore` / `ChunkStoreConstructor`. */
export class IDBChunkStore {
  private _db: IDBDatabase | null = null
  private _pending: Promise<void>
  private _opts: IDBChunkStoreOpts
  private _destroyed = false
  chunkLength: number

  constructor(pieceLength: number, opts: Record<string, unknown> = {}) {
    this.chunkLength = pieceLength
    this._opts = normalizeStoreOpts(opts)
    this._pending = this._open()
  }

  private _dbName(): string {
    if (this._opts.dbName) return this._opts.dbName
    const ih = this._opts.infoHash ?? this._opts.torrent?.infoHash
    if (ih) return `${DB_NAME}-${ih}`
    return DB_NAME
  }

  private _open(): Promise<void> {
    if (typeof indexedDB === 'undefined') {
      return Promise.reject(
        new Error('IndexedDB is not available in this environment (SSR or non-browser)')
      )
    }
    return new Promise((resolve, reject) => {
      const request = indexedDB.open(this._dbName(), DB_VERSION)

      request.onupgradeneeded = () => {
        const db = request.result
        if (!db.objectStoreNames.contains(STORE_NAME)) {
          db.createObjectStore(STORE_NAME)
        }
      }

      request.onsuccess = () => {
        if (this._destroyed) {
          request.result.close()
          reject(new Error('Database destroyed'))
          return
        }

        this._db = request.result
        resolve()
      }

      request.onerror = () => {
        reject(new Error(`Failed to open IndexedDB: ${request.error?.message}`))
      }
    })
  }

  private _getStore(mode: IDBTransactionMode): IDBObjectStore {
    if (this._destroyed) throw new Error('Database destroyed')
    if (!this._db) throw new Error('Database not open')
    const tx = this._db.transaction(STORE_NAME, mode)
    return tx.objectStore(STORE_NAME)
  }

  /** Check for a first key without reading any piece data. */
  async hasStoredChunks(): Promise<boolean> {
    await this._pending
    return new Promise((resolve, reject) => {
      const request = this._getStore('readonly').openKeyCursor()
      request.onsuccess = () => resolve(request.result !== null)
      request.onerror = () => reject(request.error)
    })
  }

  get(index: number, cb: (err: Error | null, chunk?: Uint8Array) => void): void
  get(
    index: number,
    opts: { offset?: number; length?: number },
    cb: (err: Error | null, chunk?: Uint8Array) => void
  ): void
  get(
    index: number,
    optsOrCb:
      | { offset?: number; length?: number }
      | ((err: Error | null, chunk?: Uint8Array) => void),
    cb?: (err: Error | null, chunk?: Uint8Array) => void
  ): void {
    let opts: { offset?: number; length?: number }
    let callback: (err: Error | null, chunk?: Uint8Array) => void
    if (typeof optsOrCb === 'function') {
      opts = {}
      callback = optsOrCb
    } else {
      if (cb === undefined) {
        throw new Error('IDBChunkStore.get: callback is required')
      }
      opts = optsOrCb
      callback = cb
    }

    this._pending
      .then(() => {
        const store = this._getStore('readonly')
        const req = store.get(index)

        req.onsuccess = () => {
          const data = req.result as ArrayBuffer | undefined
          if (!data) {
            callback(new Error(`Chunk ${index} not found`))
            return
          }

          const buf = new Uint8Array(data)
          const offset = opts.offset ?? 0
          const length = opts.length ?? buf.byteLength - offset

          if (offset === 0 && length === buf.byteLength) {
            callback(null, buf)
          } else {
            callback(null, buf.subarray(offset, offset + length))
          }
        }

        req.onerror = () => {
          callback(new Error(`Failed to get chunk ${index}: ${req.error?.message}`))
        }
      })
      .catch((err: Error) => callback(err))
  }

  put(
    index: number,
    chunk: Uint8Array,
    opts: Record<string, unknown>,
    cb: (err?: Error) => void
  ): void
  put(index: number, chunk: Uint8Array, cb: (err?: Error) => void): void
  put(
    index: number,
    chunk: Uint8Array,
    optsOrCb: Record<string, unknown> | ((err?: Error) => void),
    cb?: (err?: Error) => void
  ): void {
    // Support both the abstract-chunk-store 3-arg form `put(index, buf, cb)`
    // and the 4-arg `put(index, buf, opts, cb)` form. Core calls the 3-arg form.
    let callback: (err?: Error) => void
    if (typeof optsOrCb === 'function') {
      callback = optsOrCb
    } else {
      if (cb === undefined) {
        throw new Error('IDBChunkStore.put: callback is required')
      }
      callback = cb
    }

    this._pending
      .then(() => {
        const store = this._getStore('readwrite')
        const req = store.put(
          chunk.buffer.slice(chunk.byteOffset, chunk.byteOffset + chunk.byteLength),
          index
        )

        req.onsuccess = () => callback()
        req.onerror = () => {
          const err = req.error
          if (err?.name === 'QuotaExceededError') {
            console.warn(
              `[@z-torrent/core/utils/idb-chunk-store] IndexedDB quota exceeded. Piece ${index} not stored.`
            )
          }
          callback(new Error(`Failed to put chunk ${index}: ${err?.message}`))
        }
      })
      .catch((err: Error) => callback(err))
  }

  close(cb: () => void): void {
    this.destroy(cb)
  }

  destroy(cb: () => void): void {
    this._destroyed = true

    this._pending
      .then(() => {
        this._db?.close()
        this._db = null
        cb()
      })
      .catch(() => {
        this._db?.close()
        this._db = null
        cb()
      })
  }
}
