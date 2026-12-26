import BitField from 'bitfield'
import debugFactory from 'debug'
import ltDontHave from 'lt_donthave'
import { hash } from 'uint8-util'

import Wire from '../protocol/index.js'
import { once } from '../utils/once.js'
import { encodeFilePath } from './file-url.js'
import type { TorrentWire } from './types.js'

const debug = debugFactory('@z-torrent/core:webconn')

const SOCKET_TIMEOUT = 60000
const RETRY_DELAY = 10000

export interface FileWireForWebConn {
  path: string
  offset: number
  length: number
}

export class WebConn extends Wire {
  url: string
  connId: string
  private _torrent:
    | null
    | (TorrentWire & {
        path: string | null
        pieceLength: number
        files: FileWireForWebConn[]
      })
  lt_donthave!: {
    on: (event: string, listener: () => void) => void
    donthave: (index: number) => void
  }

  constructor(
    url: string,
    torrent: TorrentWire & { path: string | null; pieceLength: number; files: FileWireForWebConn[] }
  ) {
    super()

    this.url = url
    this.connId = url
    this._torrent = torrent

    this._init(url)
  }

  private _init(url: string): void {
    this.setKeepAlive(true)

    this.use(ltDontHave())

    this.once('handshake', async (infoHash: string, _peerId: string) => {
      const hex = await hash(url, 'hex')
      if (this.destroyed || !this._torrent) return
      this.handshake(infoHash, hex)

      const numPieces = this._torrent.pieces.length
      const bitfield = new BitField(numPieces)
      for (let i = 0; i < numPieces; i++) {
        bitfield.set(i, true)
      }
      this.bitfield(bitfield)
    })

    this.once('interested', () => {
      debug('interested')
      this.unchoke()
    })

    this.on('uninterested', () => {
      debug('uninterested')
    })
    this.on('choke', () => {
      debug('choke')
    })
    this.on('unchoke', () => {
      debug('unchoke')
    })
    this.on('bitfield', () => {
      debug('bitfield')
    })
    this.lt_donthave.on('donthave', () => {
      debug('donthave')
    })

    this.on('request', (pieceIndex, offset, length, callback) => {
      debug('request pieceIndex=%d offset=%d length=%d', pieceIndex, offset, length)
      this.httpRequest(pieceIndex, offset, length, (err, data) => {
        if (err) {
          this.lt_donthave.donthave(pieceIndex)

          const retryTimeout = setTimeout(() => {
            if (this.destroyed) return

            this.have(pieceIndex)
          }, RETRY_DELAY)
          retryTimeout.unref?.()
        }

        callback(err, data ?? null)
      }).catch((error: unknown) => {
        this.destroy()
        this.emit('error', error instanceof Error ? error : new Error(String(error)))
      })
    })
  }

  async httpRequest(
    pieceIndex: number,
    offset: number,
    length: number,
    cb: (err: Error | null, data?: Uint8Array) => void
  ): Promise<void> {
    cb = once(cb) as typeof cb
    if (!this._torrent) return cb(new Error('Web seed is destroyed'))
    const pieceOffset = pieceIndex * this._torrent.pieceLength
    const rangeStart = pieceOffset + offset
    const rangeEnd = rangeStart + length - 1

    const files = this._torrent.files
    let requests: Array<{
      url: string
      start: number
      end: number
      fileOffsetInRange?: number
    }>
    let base: URL
    try {
      base = new URL(this.url)
    } catch (error) {
      return cb(error as Error)
    }
    if (files.length <= 1 && !base.pathname.endsWith('/')) {
      requests = [
        {
          url: this.url,
          start: rangeStart,
          end: rangeEnd,
        },
      ]
    } else {
      const requestedFiles = files.filter(
        (file) => file.offset <= rangeEnd && file.offset + file.length > rangeStart
      )
      if (requestedFiles.length < 1) {
        return cb(new Error('Could not find file corresponding to web seed range request'))
      }

      requests = requestedFiles.map((requestedFile) => {
        const url = new URL(base)
        url.pathname = base.pathname.replace(/\/?$/, '/') + encodeFilePath(requestedFile.path)
        return {
          url: url.href,
          fileOffsetInRange: Math.max(requestedFile.offset - rangeStart, 0),
          start: Math.max(rangeStart - requestedFile.offset, 0),
          end: Math.min(requestedFile.length - 1, rangeEnd - requestedFile.offset),
        }
      })
    }
    let chunks: Uint8Array[]
    try {
      chunks = await Promise.all(
        requests.map(async ({ start, end, url }) => {
          debug(
            'Requesting url=%s pieceIndex=%d offset=%d length=%d start=%d end=%d',
            url,
            pieceIndex,
            offset,
            length,
            start,
            end
          )
          const res = await fetch(url, {
            cache: 'no-store',
            method: 'GET',
            headers: {
              'Cache-Control': 'no-store',
              'user-agent': `Z-Torrent/0.1 (https://github.com/skrylnikov/z-torrent)`,
              range: `bytes=${start}-${end}`,
            },
            signal: AbortSignal.timeout(SOCKET_TIMEOUT),
          })
          if (!res.ok) {
            throw new Error(`Unexpected HTTP status code ${res.status}`)
          }
          const data = new Uint8Array(await res.arrayBuffer())

          if (data.length !== end - start + 1) throw new Error('Unexpected web seed range length')
          debug('Got data of length %d', data.length)

          return data
        })
      )
    } catch (e) {
      return cb(e as Error)
    }

    if (chunks.length === 1 && chunks[0]?.length === length) return cb(null, chunks[0])
    // File data in v2 torrents can be separated by implicit zero padding.
    const result = new Uint8Array(length)
    for (const [i, chunk] of chunks.entries())
      result.set(chunk, requests[i]!.fileOffsetInRange ?? 0)
    cb(null, result)
  }

  override destroy(): this {
    super.destroy()
    this._torrent = null
    return this
  }
}
