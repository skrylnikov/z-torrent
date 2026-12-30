import { EventEmitter } from 'eventemitter3'
import { resolveTorrentFileMime } from '../utils/streaming-mime.js'
import mime from 'mime/lite.js'
import type { FileAttributes } from '../parse/types.js'
import { encodeFilePath } from './file-url.js'
import { readChunks } from './store-iterator.js'
import { FileIterator, type FileIteratorOptions } from './file-iterator.js'
import type { FileWire, TorrentForFile } from './types.js'

interface FileStreamOptions {
  start?: number
  end?: number
}

export interface FileMetadata {
  name: string
  path: string
  attr?: string
  attributes?: FileAttributes | undefined
  length: number
  offset: number
}

export class File extends EventEmitter implements FileWire {
  _torrent: TorrentForFile | null
  private _destroyed: boolean
  private _iterators: Set<FileIterator>
  readonly _startPiece: number
  readonly _endPiece: number

  name: string
  path: string
  attr?: string
  /** BEP 47 hints only. Permissions and symlinks are never applied. */
  readonly attributes: FileAttributes | undefined
  length: number
  size: number
  type: string
  offset: number
  done: boolean

  constructor(torrent: TorrentForFile, file: FileMetadata) {
    super()

    this._torrent = torrent
    this._destroyed = false
    this._iterators = new Set()

    this.attributes = file.attributes
    this.name = file.name
    this.path = file.path
    if (file.attr !== undefined) this.attr = file.attr
    this.length = file.length
    this.size = file.length
    this.type = resolveTorrentFileMime(this.name, mime.getType(this.name))
    this.offset = file.offset

    this.done = false

    const start = file.offset
    const end = start + file.length - 1

    this._startPiece = (start / this._torrent.pieceLength) | 0
    this._endPiece = (end / this._torrent.pieceLength) | 0

    if (this.length === 0) {
      this.done = true
      this.emit('done')
    }
  }

  get downloaded(): number {
    if (this._destroyed || !this._torrent?.bitfield) return 0

    const { pieces, bitfield, pieceLength, lastPieceLength } = this._torrent
    const { _startPiece: start, _endPiece: end } = this

    const getPieceLength = (pieceIndex: number): number =>
      pieceIndex === pieces.length - 1 ? lastPieceLength : pieceLength

    const getPieceDownloaded = (pieceIndex: number): number => {
      const len = pieceIndex === pieces.length - 1 ? lastPieceLength : pieceLength
      if (bitfield.get(pieceIndex)) {
        return len
      } else {
        return len - (pieces[pieceIndex]?.missing ?? len)
      }
    }

    let downloaded = 0
    for (let index = start; index <= end; index += 1) {
      const pieceDownloaded = getPieceDownloaded(index)
      downloaded += pieceDownloaded

      if (index === start) {
        const irrelevantFirstPieceBytes = this.offset % pieceLength
        downloaded -= Math.min(irrelevantFirstPieceBytes, pieceDownloaded)
      }

      if (index === end) {
        const irrelevantLastPieceBytes =
          getPieceLength(end) - ((this.offset + this.length) % pieceLength || pieceLength)
        downloaded -= Math.min(irrelevantLastPieceBytes, pieceDownloaded)
      }
    }

    return downloaded
  }

  get progress(): number {
    return this.length ? this.downloaded / this.length : 0
  }

  select(priority?: number): void {
    if (this.length === 0) return
    this._torrent?.select(this._startPiece, this._endPiece, priority)
  }

  deselect(): void {
    if (this.length === 0) return
    this._torrent?.deselect(this._startPiece, this._endPiece)
  }

  [Symbol.asyncIterator](opts?: Partial<FileIteratorOptions>): AsyncIterable<Uint8Array> {
    if (this.length === 0 || this._destroyed) {
      return (async function* empty(): AsyncGenerator<Uint8Array, void, unknown> {})()
    }

    const { start = 0 } = opts ?? {}
    const end = Math.min(opts?.end ?? this.length - 1, this.length - 1)

    if (this.done) {
      const torrent = this._torrent!
      return readChunks(torrent.store, torrent.pieceLength, start + this.offset, end - start + 1)
    }

    const iterator = new FileIterator(this, { ...opts, start, end })
    this._iterators.add(iterator)
    iterator.once('return', () => {
      this._iterators.delete(iterator)
    })

    return iterator
  }

  async arrayBuffer(opts: FileStreamOptions = {}): Promise<ArrayBuffer> {
    if (this._destroyed) throw new Error('File is destroyed')
    const { start = 0 } = opts
    const end = Math.min(opts?.end ?? this.length - 1, this.length - 1)

    const data = new Uint8Array(end - start + 1)
    let offset = 0
    for await (const chunk of this[Symbol.asyncIterator]({ start, end })) {
      data.set(chunk, offset)
      offset += chunk.length
    }
    return data.buffer
  }

  async blob(opts?: FileStreamOptions): Promise<Blob> {
    if (this._destroyed) throw new Error('File is destroyed')
    return new Blob([await this.arrayBuffer(opts ?? {})], { type: this.type })
  }

  stream(opts?: FileStreamOptions): ReadableStream<Uint8Array> {
    if (this._destroyed) throw new Error('File is destroyed')
    let iterator: AsyncIterator<Uint8Array> | undefined
    return new ReadableStream({
      start: () => {
        const it = this[Symbol.asyncIterator](opts) as unknown
        iterator =
          typeof (it as AsyncIterator<Uint8Array>).next === 'function'
            ? (it as AsyncIterator<Uint8Array>)
            : (it as AsyncIterable<Uint8Array>)[Symbol.asyncIterator]()
      },
      async pull(controller) {
        if (!iterator) return
        const next = await iterator.next()
        if (next.done) {
          controller.close()
        } else {
          controller.enqueue(next.value)
        }
      },
      async cancel(): Promise<void> {
        await iterator?.return?.()
      },
    })
  }

  get streamURL(): string {
    const hs = this._torrent?.client.httpServer
    if (!this._torrent || !hs) throw new Error('No server created')
    const path = encodeFilePath(this.path)
    return `${hs.pathname}/${this._torrent.infoHash}/${path}`
  }

  /** Browser: stream file to media element (video/audio). Requires createServer. */
  streamTo(elem: HTMLMediaElement): HTMLMediaElement {
    elem.src = this.streamURL
    return elem
  }

  includes(piece: number): boolean {
    return this._startPiece <= piece && this._endPiece >= piece
  }

  _destroy(): void {
    this._destroyed = true
    this._torrent = null

    for (const iterator of this._iterators) {
      iterator.destroy()
    }
    this._iterators.clear()
  }
}
