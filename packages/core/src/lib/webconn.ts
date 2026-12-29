import debugFactory from 'debug'
import { hash } from 'uint8-util'

import { BitField } from '../protocol/bitfield.js'
import { LtDontHave } from '../protocol/lt-donthave.js'
import Wire from '../protocol/index.js'
import { once } from '../utils/once.js'
import { encodeFilePath } from './file-url.js'
import type { TorrentWire } from './types.js'

const debug = debugFactory('@z-torrent/core:webconn')

const SOCKET_TIMEOUT = 60000
const RETRY_DELAY = 10000

async function readSeedBody(response: Response, limit: number): Promise<Uint8Array> {
  const reader = response.body?.getReader()
  if (!reader) throw new Error('Empty HTTP seed response')
  const data = new Uint8Array(limit)
  let size = 0
  while (true) {
    const { done, value } = await reader.read()
    if (done) return data.subarray(0, size)
    if (size + value.length > limit) {
      await reader.cancel()
      throw new Error('Oversized HTTP seed response')
    }
    data.set(value, size)
    size += value.length
  }
}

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
  readonly #pieceHash: string | undefined
  #retry: ReturnType<typeof setTimeout> | undefined
  #delay = RETRY_DELAY
  #abort = new AbortController()
  declare lt_donthave: LtDontHave

  constructor(
    url: string,
    torrent: TorrentWire & {
      path: string | null
      pieceLength: number
      files: FileWireForWebConn[]
    },
    pieceHash?: string
  ) {
    super()

    this.url = url
    this.connId = pieceHash ? 'bep17:' + url : url
    this.#pieceHash = pieceHash?.replace(/../g, '%$&')
    this._torrent = torrent

    this._init(this.connId)
  }

  private _init(url: string): void {
    this.setKeepAlive(true)

    this.use(LtDontHave)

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
        if (err && !this.#pieceHash) {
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
    if (this.#pieceHash) {
      if (this.#retry) return cb(new Error('HTTP seed is busy'))
      const size =
        pieceIndex === this._torrent.pieces.length - 1
          ? this._torrent.lastPieceLength
          : this._torrent.pieceLength
      const url = new URL(this.url)
      url.search += (url.search ? '&' : '') + `info_hash=${this.#pieceHash}&piece=${pieceIndex}`
      if (offset || length !== size) url.search += `&ranges=${offset}-${offset + length - 1}`
      let delay = this.#delay
      let data: Uint8Array
      try {
        const response = await fetch(url, {
          cache: 'no-store',
          redirect: 'error',
          signal: AbortSignal.any([this.#abort.signal, AbortSignal.timeout(SOCKET_TIMEOUT)]),
        })
        if (response.status === 503) {
          const seconds = new TextDecoder().decode(await readSeedBody(response, 32)).trim()
          if (/^\d+$/.test(seconds))
            delay = Math.min(2147483647, Math.max(1, Number(seconds)) * 1000)
        } else if (response.status !== 200) {
          await response.body?.cancel()
        }
        if (response.status !== 200)
          throw new Error(`Unexpected HTTP seed status ${response.status}`)
        data = await readSeedBody(response, length)
        if (data.length !== length) throw new Error('Unexpected HTTP seed length')
        this.#delay = RETRY_DELAY
      } catch (error) {
        if (!this.destroyed && !this.#retry) {
          this.choke()
          this.#delay = Math.min(this.#delay * 2, 300000)
          this.#retry = setTimeout(() => {
            this.#retry = undefined
            if (!this.destroyed) this.unchoke()
          }, delay)
          this.#retry.unref?.()
        }
        return cb(error as Error)
      }
      return cb(null, data)
    }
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
        (file) =>
          file.length > 0 && file.offset <= rangeEnd && file.offset + file.length > rangeStart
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
    clearTimeout(this.#retry)
    this.#abort.abort()
    super.destroy()
    this._torrent = null
    return this
  }
}
