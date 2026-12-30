import debugFactory from 'debug'
import { EventEmitter } from 'eventemitter3'

import type { FileWire, TorrentWire } from './types.js'

const debug = debugFactory('@z-torrent/core:file-iterator')

export interface FileIteratorOptions {
  start: number
  end: number
  /** Read the first two pieces on demand while the browser probes a media range. */
  probe?: boolean
}

export class FileIterator extends EventEmitter implements AsyncIterator<Uint8Array> {
  #torrent: TorrentWire
  readonly #pieceLength: number
  readonly #startPiece: number
  readonly #endPiece: number
  readonly #prefetchFrom: number
  #window: [number, number][] = []
  #piece: number
  #offset: number
  #missing: number
  readonly #criticalLength: number
  destroyed: boolean

  constructor(file: FileWire, { start, end, probe }: FileIteratorOptions) {
    super()

    if (!file._torrent) throw new Error('File is destroyed')
    this.#torrent = file._torrent

    this.#pieceLength = file._torrent.pieceLength

    this.#startPiece = ((start + file.offset) / this.#pieceLength) | 0
    this.#endPiece = ((end + file.offset) / this.#pieceLength) | 0
    this.#prefetchFrom = this.#startPiece + (probe ? 2 : 0)

    this.#piece = this.#startPiece
    this.#offset = start + file.offset - this.#startPiece * this.#pieceLength

    this.#missing = end - start + 1
    this.#criticalLength = Math.min(((1024 * 1024) / this.#pieceLength) | 0, 2)

    this.#selectWindow()
    this.destroyed = false
  }

  #clearWindow(): void {
    for (const [from, to] of this.#window) this.#torrent.deselectStreamPieces(from, to)
    this.#window.length = 0
  }

  #selectWindow(): void {
    const rate = this.#torrent.playbackBps
    const end = (seconds: number): number =>
      rate
        ? Math.min(
            this.#endPiece,
            this.#piece + Math.ceil((this.#offset + rate * seconds) / this.#pieceLength) - 1
          )
        : this.#endPiece
    const probing = this.#piece < this.#prefetchFrom
    const near = probing ? this.#piece : end(10)
    const far = probing ? this.#piece : end(60)
    this.#clearWindow()
    this.#window.push([this.#piece, near])
    this.#torrent.selectStreamPieces(this.#piece, near, !!rate)
    if (far > near) {
      this.#window.push([near + 1, far])
      this.#torrent.selectStreamPieces(near + 1, far)
    }
  }

  [Symbol.asyncIterator](): AsyncIterator<Uint8Array> {
    return this
  }

  next(): Promise<IteratorResult<Uint8Array>> {
    const afterProbe = this.#piece > this.#startPiece && this.#piece <= this.#prefetchFrom
    if (
      afterProbe &&
      this.#piece < this.#endPiece &&
      !this.destroyed &&
      !this.#torrent.bitfield?.get(this.#piece)
    ) {
      // Allow the Service Worker to cancel its speculative pull after the decoder changes ranges.
      return new Promise<void>((resolve) => setTimeout(resolve, 16)).then(() => this.#read())
    }
    return this.#read()
  }

  #read(): Promise<IteratorResult<Uint8Array>> {
    return new Promise((resolve) => {
      if (this.#missing === 0 || this.destroyed) {
        resolve({ done: true, value: undefined })
        this.destroy()
        return
      }

      const pump = (index: number, opts: { length: number; offset: number }): void => {
        const bf = this.#torrent.bitfield
        if (!bf || !bf.get(index)) {
          const listener = (...args: unknown[]): void => {
            const i = args[0] as number
            if (i === index || this.destroyed) {
              this.#torrent.removeListener('verified', listener)
              this.removeListener('return', listener)
              if (i === index) {
                pump(index, opts)
              } else {
                resolve({ done: true, value: undefined })
              }
            }
          }

          this.#torrent.on('verified', listener)
          this.once('return', listener)
          this.#torrent.critical(
            index,
            index < this.#prefetchFrom ? index : index + this.#criticalLength
          )
          return
        }

        if (this.destroyed) {
          resolve({ done: true, value: undefined })
          return
        }

        const store = this.#torrent.store
        if (!store) {
          resolve({ done: true, value: undefined })
          return
        }

        store.get(index, opts, (err: Error | null, buffer?: Uint8Array) => {
          if (this.destroyed) {
            resolve({ done: true, value: undefined })
            return
          }
          debug('read %s and yielding (length %s) (err %s)', index, buffer?.length, err?.message)

          if (err) {
            this.destroy(undefined, err)
            resolve({ done: true, value: undefined })
            return
          }

          resolve({ value: buffer!, done: false })
        })
      }

      if (
        this.#piece !== this.#startPiece &&
        (this.#torrent.playbackBps || this.#piece <= this.#prefetchFrom)
      )
        this.#selectWindow()
      const length = Math.min(this.#missing, this.#pieceLength - this.#offset)

      pump(this.#piece++, { length, offset: this.#offset })
      this.#missing -= length
      this.#offset = 0
    })
  }

  async return(): Promise<IteratorResult<Uint8Array>> {
    this.destroy()
    return { done: true, value: undefined }
  }

  async throw(err: Error): Promise<IteratorResult<Uint8Array>> {
    throw err
  }

  destroy(cb?: (err?: Error) => void, err?: Error): void {
    if (this.destroyed) return
    this.destroyed = true
    if (!this.#torrent.destroyed) {
      this.#clearWindow()
    }
    this.emit('return')
    cb?.(err)
  }
}
