import { EventEmitter } from 'node:events'
import { basename } from 'node:path'

import type { NativeTorrent } from './native-torrent.js'

interface RangeOptions {
  start?: number
  end?: number
}

export interface NativeEntry {
  path: string
  length: number
  offset: number
  attributes?: { hidden: boolean; executable: boolean; sha1: string | null; symlink: string | null }
  stream_url?: string
}

/** Verified file ranges from Rust, using inclusive end offsets like the JS client. */
export class NativeFile extends EventEmitter {
  /** BEP 47 metadata. Links and executable bits are never applied. */
  get attributes(): NativeEntry['attributes'] {
    return this.entry.attributes
  }
  readonly name: string
  readonly length: number
  readonly size: number
  readonly offset: number
  readonly path: string
  downloaded = 0
  done = false

  constructor(
    private readonly torrent: NativeTorrent,
    private readonly index: number,
    private readonly entry: NativeEntry
  ) {
    super()
    this.path = entry.path
    this.offset = entry.offset
    this.name = basename(this.path)
    this.length = this.size = entry.length
  }

  get progress(): number {
    return this.length ? this.downloaded / this.length : 0
  }
  get streamURL(): string {
    if (!this.entry.stream_url)
      throw new Error('Enable native.http_listen before opening the client')
    return this.entry.stream_url
  }

  select(priority = 0): void {
    if (this.length)
      this.torrent.select(
        Math.floor(this.offset / this.torrent.pieceLength),
        Math.floor((this.offset + this.length - 1) / this.torrent.pieceLength),
        priority
      )
  }

  deselect(): void {
    if (this.length)
      this.torrent.deselect(
        Math.floor(this.offset / this.torrent.pieceLength),
        Math.floor((this.offset + this.length - 1) / this.torrent.pieceLength)
      )
  }

  private bounds({ start = 0, end = this.length - 1 }: RangeOptions): [number, number] {
    if (
      !Number.isSafeInteger(start) ||
      !Number.isSafeInteger(end) ||
      start < 0 ||
      start > this.length ||
      end < start - 1
    )
      throw new RangeError('Invalid file range')
    return [start, Math.min(end, this.length - 1) + 1]
  }

  async *[Symbol.asyncIterator](options: RangeOptions = {}): AsyncGenerator<Uint8Array> {
    const [start, stop] = this.bounds(options)
    for (let offset = start; offset < stop;) {
      const length = Math.min(256 * 1024, stop - offset)
      const data = await this.torrent.read(this.index, offset, length)
      if (data.length !== length) throw new Error('Short native read')
      offset += data.length
      yield data
    }
  }

  async arrayBuffer(options: RangeOptions = {}): Promise<ArrayBuffer> {
    const [start, stop] = this.bounds(options)
    const data = new Uint8Array(stop - start)
    let offset = 0
    for await (const chunk of this[Symbol.asyncIterator](options)) {
      data.set(chunk, offset)
      offset += chunk.length
    }
    return data.buffer
  }

  stream(options: RangeOptions = {}): ReadableStream<Uint8Array> {
    const iterator = this[Symbol.asyncIterator](options)
    return new ReadableStream({
      async pull(controller) {
        const part = await iterator.next()
        if (part.done) controller.close()
        else controller.enqueue(part.value)
      },
      async cancel() {
        await iterator.return(undefined)
      },
    })
  }
}
