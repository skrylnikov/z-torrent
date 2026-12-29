import { stat, type ReadStream } from 'node:fs'
import type { Readable } from 'node:stream'
import corePath from 'path'

import bencode from 'bencode'
import { hash, hex2arr, text2arr } from 'uint8-util'

import { binaryPieceLayers } from '@z-torrent/core/merkle-tree'
import { parseTorrentSync, encodeTorrentHints, type TorrentHints } from '@z-torrent/core/parse'
import { calcPieceLength, joinStreams, pieceBlocks } from '@z-torrent/core/utils'

import { feedFiles, padFeed, type FeedOptions } from './feed.js'
import { signTorrent, type Publisher } from './signing.js'
import { getFiles, isJunk } from './get-files.js'
import { addFileToV2Torrent, buildHybridV1Layout, toBep52PieceLength } from './bep52-build.js'

export const announceList = [
  ['udp://tracker.leechers-paradise.org:6969'],
  ['udp://tracker.coppersurfer.tk:6969'],
  ['udp://tracker.opentrackr.org:1337'],
  ['udp://explodie.org:6969'],
  ['udp://tracker.empire-js.us:1337'],
  ['wss://tracker.btorrent.xyz'],
  ['wss://tracker.openwebtorrent.com'],
  ['wss://tracker.webtorrent.dev'],
]

const pathSymbol = Symbol('itemPath')

export type { FeedOptions } from './feed.js'

export interface FileItem {
  attr?: string
  sha1?: Uint8Array
  getStream?: AsyncIterable<Uint8Array> | Iterable<Uint8Array> | (() => ReadStream)
  length: number
  path?: string[]
  fullPath?: string
  name?: string
  unknownName?: boolean
  [pathSymbol]?: string[]
}

export interface CreateTorrentOptions extends TorrentHints {
  /** Publish the named files in a directory as a BEP 49 feed. */
  feed?: FeedOptions
  /** Create a BEP 35 RSA/SHA-256 signature with a local publisher certificate. */
  signing?: Publisher
  name?: string
  creationDate?: Date | number
  comment?: string
  createdBy?: string
  private?: boolean | number
  pieceLength?: number
  maxPieceLength?: number
  announceList?: string[][]
  announce?: string | string[]
  /** BEP 17 piece endpoints. */
  httpSeeds?: string[]
  urlList?: string | string[]
  info?: Record<string, unknown>
  onProgress?: (hashedLength: number, totalLength: number) => void
  filterJunkFiles?: boolean
  sslCert?: string
  singleFileTorrent?: boolean
  /** BEP 52: `v2` (metadata v2 only), `hybrid` (v1 + v2), default `v1` */
  protocolVersion?: 'v1' | 'v2' | 'hybrid'
}

type InputItem = string | File | Blob | Uint8Array | Readable | FileItem

class CreateTorrentImpl {
  static readonly #MAX_OUTSTANDING_HASHES = 5

  static #isJunkPath(segments: string[]): boolean {
    const filename = segments[segments.length - 1]
    if (!filename) return false
    return filename[0] === '.' && isJunk(filename)
  }

  static #sumLength(this: void, sum: number, file: FileItem): number {
    return sum + file.length
  }

  static #isBlob(obj: unknown): boolean {
    return typeof Blob !== 'undefined' && obj instanceof Blob
  }

  static #isFileList(obj: unknown): boolean {
    return typeof FileList !== 'undefined' && obj instanceof FileList
  }

  static #isReadable(obj: unknown): boolean {
    return typeof obj === 'object' && obj != null && typeof (obj as Readable).pipe === 'function'
  }

  static async *#readStream(readable: Readable, file: FileItem): AsyncGenerator<Uint8Array> {
    for await (const value of readable as AsyncIterable<Uint8Array | string>) {
      const chunk = typeof value === 'string' ? text2arr(value) : value
      file.length += chunk.length
      yield chunk
    }
  }

  static async #readFileBuffer(file: FileItem): Promise<Uint8Array> {
    const chunks: Uint8Array[] = []
    let n = 0
    for await (const c of CreateTorrentImpl.#streamSource(file.getStream!)) {
      chunks.push(c)
      n += c.length
    }
    const out = new Uint8Array(n)
    let o = 0
    for (const c of chunks) {
      out.set(c, o)
      o += c.length
    }
    return out
  }

  static async *#streamSource(
    source: AsyncIterable<Uint8Array> | Iterable<Uint8Array> | (() => ReadStream)
  ): AsyncGenerator<Uint8Array> {
    if (typeof source === 'function') {
      const rs = source()
      for await (const chunk of rs as unknown as AsyncIterable<Uint8Array>) {
        yield chunk
      }
      return
    }
    for await (const chunk of source) {
      yield chunk
    }
  }

  static async #getPieceList(
    files: FileItem[],
    pieceLength: number,
    estimatedTorrentLength: number,
    opts: CreateTorrentOptions,
    cb: (err: Error | null, pieces?: Uint8Array, length?: number) => void
  ): Promise<void> {
    const pieces: string[] = []
    let length = 0
    let hashedLength = 0

    const pending = new Set<Promise<void>>()
    let failure: Error | undefined
    let index = 0

    try {
      const streams = files.map((file) => CreateTorrentImpl.#streamSource(file.getStream!))
      const iterator = pieceBlocks(joinStreams(streams), pieceLength)
      for await (const chunk of iterator) {
        if (failure) break
        const piece = index++
        length += chunk.length
        const task = hash(chunk, 'hex')
          .then((digest) => {
            if (failure) return
            pieces[piece] = digest
            hashedLength += chunk.length
            opts.onProgress?.(hashedLength, estimatedTorrentLength)
          })
          .catch((err: unknown) => {
            failure ??= err instanceof Error ? err : new Error(String(err))
          })
          .finally(() => pending.delete(task))
        pending.add(task)
        if (pending.size >= CreateTorrentImpl.#MAX_OUTSTANDING_HASHES) await Promise.race(pending)
      }
    } catch (err) {
      failure ??= err instanceof Error ? err : new Error(String(err))
    }
    await Promise.all(pending)
    if (failure) return cb(failure)
    cb(null, hex2arr(pieces.join('')), length)
  }

  static async #hashV1BufferToPieces(
    buf: Uint8Array,
    pieceLength: number,
    estimatedTorrentLength: number,
    opts: CreateTorrentOptions
  ): Promise<Uint8Array> {
    const nPieces = Math.max(1, Math.ceil(buf.length / pieceLength))
    const pieces: string[] = new Array<string>(nPieces)
    let hashedLength = 0
    const onProgress = opts.onProgress
    for (let i = 0; i < nPieces; i++) {
      const start = i * pieceLength
      const chunk = buf.subarray(start, Math.min(start + pieceLength, buf.length))
      pieces[i] = await hash(chunk as Uint8Array<ArrayBuffer>, 'hex')
      hashedLength += chunk.length
      if (onProgress) onProgress(hashedLength, estimatedTorrentLength)
    }
    return hex2arr(pieces.join(''))
  }

  static async #finish(
    torrent: Record<string, unknown>,
    opts: CreateTorrentOptions,
    cb: (err: Error | null, torrent?: Uint8Array) => void
  ): Promise<void> {
    let encoded: Uint8Array
    try {
      Object.assign(torrent, encodeTorrentHints(opts, torrent['info'] as Record<string, unknown>))
      if (opts.signing) await signTorrent(torrent, opts.signing)
      encoded = bencode.encode(torrent)
      if (opts.feed) {
        if (encoded.length > 64 << 20) throw new Error('Feed too large')
        parseTorrentSync(encoded)
      }
    } catch (error) {
      return cb(error instanceof Error ? error : new Error(String(error)))
    }
    cb(null, encoded)
  }

  static async #buildTorrentBep52(
    files: FileItem[],
    pieceLength: number,
    estimatedTorrentLength: number,
    opts: CreateTorrentOptions,
    torrent: Record<string, unknown>,
    proto: 'v2' | 'hybrid',
    cb: (err: Error | null, torrent?: Uint8Array) => void
  ): Promise<void> {
    try {
      const pl = toBep52PieceLength(pieceLength)
      const buffers = await Promise.all(files.map((f) => CreateTorrentImpl.#readFileBuffer(f)))
      const fileTree: Record<string, unknown> = {}
      const pieceLayers: Record<string, Uint8Array> = {}

      for (let i = 0; i < files.length; i++) {
        const file = files[i]!
        const data = buffers[i]!
        const path =
          opts.singleFileTorrent || !file.path?.length
            ? [opts.name || 'Unnamed Torrent']
            : file.path
        addFileToV2Torrent(fileTree, pieceLayers, path, data, pl)
      }

      const info = torrent['info'] as Record<string, unknown>
      info['piece length'] = pl
      info['meta version'] = 2
      info['file tree'] = fileTree

      if (proto === 'hybrid') {
        if (!opts.singleFileTorrent) {
          const { v1Buffer, infoFiles } = buildHybridV1Layout(files, buffers, pl)
          info['pieces'] = await CreateTorrentImpl.#hashV1BufferToPieces(
            v1Buffer,
            pl,
            estimatedTorrentLength,
            opts
          )
          info['files'] = infoFiles
        } else {
          const buf = buffers[0]!
          info['pieces'] = await CreateTorrentImpl.#hashV1BufferToPieces(
            buf,
            pl,
            estimatedTorrentLength,
            opts
          )
          info['length'] = buf.length
        }
      }

      torrent['piece layers'] = binaryPieceLayers(pieceLayers)

      files.forEach((file) => {
        delete file.getStream
      })

      void CreateTorrentImpl.#finish(torrent, opts, cb)
    } catch (err) {
      cb(err as Error)
    }
  }

  static #onFiles(
    files: FileItem[],
    opts: CreateTorrentOptions,
    cb: (err: Error | null, torrent?: Uint8Array) => void
  ): void {
    let list = opts.announceList

    if (!list) {
      if (typeof opts.announce === 'string') list = [[opts.announce]]
      else if (Array.isArray(opts.announce)) {
        list = opts.announce.map((u) => [u])
      }
    }

    if (!list) list = []

    const g = globalThis as typeof globalThis & {
      WEBTORRENT_ANNOUNCE?: string | string[]
    }
    const isPrivate = !!(opts.info?.['private'] ?? opts.private)
    if (!isPrivate && g.WEBTORRENT_ANNOUNCE) {
      if (typeof g.WEBTORRENT_ANNOUNCE === 'string') {
        list.push([g.WEBTORRENT_ANNOUNCE])
      } else if (Array.isArray(g.WEBTORRENT_ANNOUNCE)) {
        list = list.concat(g.WEBTORRENT_ANNOUNCE.map((u: string) => [u]))
      }
    }

    if (!isPrivate && opts.announce === undefined && opts.announceList === undefined) {
      list = list.concat(announceList)
    }

    if (typeof opts.urlList === 'string') opts.urlList = [opts.urlList]

    const torrent: Record<string, unknown> = {
      info: {
        name: opts.name,
      },
      'creation date': Math.ceil((Number(opts.creationDate) || Date.now()) / 1000),
      encoding: 'UTF-8',
    }

    if (list.length !== 0) {
      torrent['announce'] = list[0]![0]!
      torrent['announce-list'] = list
    }

    if (opts.comment !== undefined) torrent['comment'] = opts.comment

    if (opts.createdBy !== undefined) torrent['created by'] = opts.createdBy

    if (opts.private !== undefined)
      (torrent['info'] as Record<string, unknown>)['private'] = Number(opts.private)

    if (opts.info !== undefined)
      Object.assign(torrent['info'] as Record<string, unknown>, opts.info)

    if (opts.sslCert !== undefined)
      (torrent['info'] as Record<string, unknown>)['ssl-cert'] = opts.sslCert

    if (opts.httpSeeds?.length) torrent['httpseeds'] = opts.httpSeeds
    if (opts.urlList !== undefined) torrent['url-list'] = opts.urlList

    let estimatedTorrentLength = files.reduce(CreateTorrentImpl.#sumLength, 0)
    let pieceLength =
      opts.pieceLength || Math.min(calcPieceLength(estimatedTorrentLength), opts.maxPieceLength!)
    const proto = opts.protocolVersion ?? 'v1'

    if (opts.feed) {
      pieceLength = opts.pieceLength ?? 16384
      if (
        proto !== 'v1' ||
        pieceLength < 16384 ||
        pieceLength > 16 << 20 ||
        !Number.isInteger(Math.log2(pieceLength))
      )
        return cb(
          new Error('Expected v1 feed with a power-of-two piece length from 16 KiB to 16 MiB')
        )
      const info = torrent['info'] as Record<string, unknown>
      const { archive, archive_next, prev, source } = opts.feed
      info['bep49'] = {
        ...(archive ? { archive: 1 } : {}),
        ...(archive_next !== undefined ? { 'archive next': archive_next } : {}),
        ...(prev !== undefined ? { prev } : {}),
        ...(source !== undefined ? { 'bep46 source': source } : {}),
      }
      files = padFeed(files, pieceLength)
      estimatedTorrentLength = files.reduce(CreateTorrentImpl.#sumLength, 0)
      if ((estimatedTorrentLength / pieceLength) * 20 > 64 << 20)
        return cb(new Error('Feed too large'))
    }
    if (proto !== 'v1') {
      pieceLength = toBep52PieceLength(pieceLength)
    }
    ;(torrent['info'] as Record<string, unknown>)['piece length'] = pieceLength

    if (proto === 'v2' || proto === 'hybrid') {
      void CreateTorrentImpl.#buildTorrentBep52(
        files,
        pieceLength,
        estimatedTorrentLength,
        opts,
        torrent,
        proto,
        cb
      )
      return
    }

    void CreateTorrentImpl.#getPieceList(
      files,
      pieceLength,
      estimatedTorrentLength,
      opts,
      (err, pieces, torrentLength) => {
        if (err) return cb(err)
        ;(torrent['info'] as Record<string, unknown>)['pieces'] = pieces

        files.forEach((file) => {
          delete file.getStream
        })

        if (opts.singleFileTorrent) {
          ;(torrent['info'] as Record<string, unknown>)['length'] = torrentLength
        } else {
          ;(torrent['info'] as Record<string, unknown>)['files'] = files
        }

        void CreateTorrentImpl.#finish(torrent, opts, cb)
      }
    )
  }

  static #parseInput(
    input: InputItem | InputItem[],
    opts: CreateTorrentOptions,
    cb: (err: Error | null, files?: FileItem[], single?: boolean) => void
  ): void {
    let items: InputItem[]
    if (CreateTorrentImpl.#isFileList(input)) {
      items = Array.from(input as unknown as FileList) as unknown as InputItem[]
    } else if (!Array.isArray(input)) {
      items = [input]
    } else {
      items = input
    }

    if (items.length === 0) throw new Error('invalid input type')

    items.forEach((item) => {
      if (item == null) throw new Error(`invalid input type: ${String(item)}`)
    })

    items = items.map((item) => {
      const fileWithPath = item as File & { path?: string }
      if (
        CreateTorrentImpl.#isBlob(item) &&
        typeof fileWithPath.path === 'string' &&
        typeof getFiles === 'function'
      )
        return fileWithPath.path as InputItem
      return item
    })

    if (
      opts.name !== undefined &&
      items.length === 1 &&
      typeof items[0] !== 'string' &&
      !(items[0] as FileItem).name
    )
      (items[0] as FileItem).name = opts.name

    let commonPrefix: string | null = null
    items.forEach((item, i) => {
      if (typeof item === 'string') {
        return
      }

      let itemPath = (item as FileItem).fullPath || (item as FileItem).name
      if (!itemPath) {
        itemPath = `Unknown File ${i + 1}`
        ;(item as FileItem).unknownName = true
      }

      ;(item as FileItem)[pathSymbol] = itemPath.split('/')

      if (!(item as FileItem)[pathSymbol]![0]) {
        ;(item as FileItem)[pathSymbol]!.shift()
      }

      if ((item as FileItem)[pathSymbol]!.length < 2) {
        commonPrefix = null
      } else if (i === 0 && items.length > 1) {
        commonPrefix = (item as FileItem)[pathSymbol]![0] ?? null
      } else if ((item as FileItem)[pathSymbol]![0] !== commonPrefix) {
        commonPrefix = null
      }
    })

    const filterJunkFiles = opts.filterJunkFiles === undefined ? true : opts.filterJunkFiles
    if (filterJunkFiles) {
      items = items.filter((item) => {
        if (typeof item === 'string') {
          return true
        }
        return !CreateTorrentImpl.#isJunkPath((item as FileItem)[pathSymbol]!)
      })
    }

    if (commonPrefix) {
      items.forEach((item) => {
        const pathless =
          (ArrayBuffer.isView(item) || CreateTorrentImpl.#isReadable(item)) &&
          !(item as FileItem)[pathSymbol]
        if (typeof item === 'string' || pathless) return
        ;(item as FileItem)[pathSymbol]!.shift()
      })
    }

    if (!opts.name && commonPrefix) {
      opts.name = commonPrefix
    }

    if (!opts.name) {
      items.some((item) => {
        if (typeof item === 'string') {
          opts.name = corePath.basename(item)
          return true
        } else if (!(item as FileItem).unknownName) {
          const name = (item as FileItem)[pathSymbol]?.at(-1)
          if (name === undefined) return false
          opts.name = name
          return true
        }
        return false
      })
    }

    if (!opts.name) {
      opts.name = 'Unnamed Torrent'
    }

    if (!opts.maxPieceLength) {
      opts.maxPieceLength = 4 * 1024 * 1024
    }

    if (opts.feed) {
      if (items.length !== 1 || typeof items[0] !== 'string')
        return queueMicrotask(() => cb(new Error('Expected a feed directory')))
      void feedFiles(items[0], opts.feed, opts.signing?.privateKeyPath).then(
        (files) => cb(null, files, false),
        (error: unknown) => cb(error instanceof Error ? error : new Error(String(error)))
      )
      return
    }

    const numPaths = items.reduce((sum, item) => sum + Number(typeof item === 'string'), 0)

    let isSingleFileTorrent = items.length === 1

    if (items.length === 1 && typeof items[0] === 'string') {
      if (typeof getFiles !== 'function') {
        throw new Error('filesystem paths do not work in the browser')
      }
      stat(items[0], (err, stats) => {
        if (err) return cb(err)
        isSingleFileTorrent = stats.isFile()
        processInput()
      })
    } else {
      queueMicrotask(processInput)
    }

    function processInput(): void {
      const files = items.map(async (item): Promise<FileItem | FileItem[]> => {
        const file: FileItem = {
          length: 0,
        }

        if (CreateTorrentImpl.#isBlob(item)) {
          file.getStream = (item as File).stream() as unknown as AsyncIterable<Uint8Array>
          file.length = (item as Blob).size
        } else if (ArrayBuffer.isView(item)) {
          file.getStream = [item as Uint8Array]
          file.length = (item as Uint8Array).length
        } else if (CreateTorrentImpl.#isReadable(item)) {
          file.getStream = CreateTorrentImpl.#readStream(item as Readable, file)
          file.length = 0
        } else if (typeof item === 'string') {
          if (typeof getFiles !== 'function') {
            throw new Error('filesystem paths do not work in the browser')
          }
          const keepRoot = numPaths > 1 || isSingleFileTorrent
          return getFiles(item, keepRoot, opts.signing?.privateKeyPath)
        } else {
          throw new Error('invalid input type')
        }
        const itemPath = (item as FileItem)[pathSymbol]
        if (itemPath) file.path = itemPath
        return file
      })
      void Promise.all(files).then(
        (results) => {
          const flat = results.flat()
          if (opts.protocolVersion === 'v2' || opts.protocolVersion === 'hybrid') {
            // Compare path components in file-tree order for both hashing and seeding.
            flat.sort((a, b) => {
              const left = a.path ?? []
              const right = b.path ?? []
              for (let i = 0; i < Math.min(left.length, right.length); i++) {
                if (left[i] !== right[i]) return left[i]! < right[i]! ? -1 : 1
              }
              return left.length - right.length
            })
          }
          cb(null, flat, isSingleFileTorrent)
        },
        (err: unknown) => cb(err instanceof Error ? err : new Error(String(err)))
      )
    }
  }

  static execCreate(
    input: InputItem | InputItem[],
    opts?: CreateTorrentOptions | ((err: Error | null, torrent?: Uint8Array) => void),
    cb?: (err: Error | null, torrent?: Uint8Array) => void
  ): void {
    if (typeof opts === 'function') [opts, cb] = [undefined, opts]
    opts = opts ? Object.assign({}, opts) : {}

    CreateTorrentImpl.#parseInput(input, opts, (err, files, singleFileTorrent) => {
      if (err) return cb!(err)
      if (singleFileTorrent !== undefined) opts!.singleFileTorrent = singleFileTorrent
      CreateTorrentImpl.#onFiles(files!, opts!, cb!)
    })
  }

  static execParseInput(
    input: InputItem | InputItem[],
    opts?:
      | CreateTorrentOptions
      | ((err: Error | null, files?: FileItem[], single?: boolean) => void),
    cb?: (err: Error | null, files?: FileItem[], single?: boolean) => void
  ): void {
    if (typeof opts === 'function') [opts, cb] = [undefined, opts]
    opts = opts ? Object.assign({}, opts) : {}
    CreateTorrentImpl.#parseInput(input, opts, cb!)
  }
}

export function createTorrent(
  input: InputItem | InputItem[],
  opts?: CreateTorrentOptions | ((err: Error | null, torrent?: Uint8Array) => void),
  cb?: (err: Error | null, torrent?: Uint8Array) => void
): void {
  CreateTorrentImpl.execCreate(input, opts, cb)
}

export function parseInput(
  input: InputItem | InputItem[],
  opts?: CreateTorrentOptions | ((err: Error | null, files?: FileItem[], single?: boolean) => void),
  cb?: (err: Error | null, files?: FileItem[], single?: boolean) => void
): void {
  CreateTorrentImpl.execParseInput(input, opts, cb)
}
