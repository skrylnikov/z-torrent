import { sha1 } from '@noble/hashes/sha1'
import { sha256 } from '@noble/hashes/sha256'
import bencode from 'bencode'
import { arr2hex, hex2arr, text2arr, arr2text } from 'uint8-util'

import { magnet } from '../magnet/index.js'
import { parseFeed } from './feed.js'
import {
  BEP52_BLOCK_SIZE,
  binaryPieceLayers,
  fileRootFromPieceLayer,
  pieceLayerRoot,
} from '../merkle-tree/index.js'
import type { TorrentHints, Instance, FileTree, FileTreeEntry, V2FileLayoutEntry } from './types.js'

type TorrentInput =
  | string
  | Uint8Array
  | (Omit<Instance, 'announce'> & { announce?: string | string[] | undefined })

function fileProperties(
  file: Record<string, unknown>
): Pick<V2FileLayoutEntry, 'length' | 'attr' | 'attributes'> {
  const raw = file['attr']
  const attr = raw instanceof Uint8Array ? arr2text(raw) : typeof raw === 'string' ? raw : ''
  const digest = file['sha1']
  if (digest !== undefined && (!(digest instanceof Uint8Array) || digest.length !== 20))
    throw new Error('Invalid file sha1')
  let symlink: string | null = null
  if (attr.includes('l')) {
    if (attr.includes('p') || (file['length'] !== undefined && file['length'] !== 0))
      throw new Error('Invalid symlink length')
    const target = file['symlink path']
    if (!Array.isArray(target) || !target.length) throw new Error('Missing symlink target')
    symlink = target
      .map((value: unknown) => {
        const part = value instanceof Uint8Array ? arr2text(value) : value
        if (
          typeof part !== 'string' ||
          !part ||
          part === '.' ||
          part === '..' ||
          part.includes('\0') ||
          /[\\/:]/.test(part)
        )
          throw new Error('Invalid symlink target')
        return part
      })
      .join('/')
  }
  const length = symlink ? 0 : file['length']
  if (typeof length !== 'number' || !Number.isSafeInteger(length) || length < 0)
    throw new Error('Invalid file length')
  const hidden = attr.includes('h')
  const executable = attr.includes('x')
  const sha1 = digest ? arr2hex(digest) : null
  const out: Pick<V2FileLayoutEntry, 'length' | 'attr' | 'attributes'> = { length }
  if (attr) out.attr = attr
  if (hidden || executable || sha1 || symlink)
    out.attributes = { hidden, executable, sha1, symlink }
  return out
}

const MAX_HINTS = 256

function readHints(...dicts: Record<string, unknown>[]): TorrentHints {
  const similar = new Set<string>()
  const collections = new Set<string>()
  const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })
  for (const dict of dicts) {
    for (const key of ['similar', 'collections']) {
      const values = dict[key]
      if (!Array.isArray(values)) continue
      for (const value of values) {
        if (similar.size + collections.size >= MAX_HINTS) break
        if (!(value instanceof Uint8Array)) continue
        if (key === 'similar') {
          if (value.length === 20) similar.add(arr2hex(value))
        } else if (value.length && value.length <= 256) {
          try {
            collections.add(utf8.decode(value))
          } catch {
            // Invalid optional hints do not invalidate the torrent.
          }
        }
      }
    }
  }
  const hints: TorrentHints = {}
  if (similar.size) hints.similar = [...similar]
  if (collections.size) hints.collections = [...collections]
  return hints
}

/** Encode outer BEP 38 hints without modifying the hashed info dictionary. */
export function encodeTorrentHints(
  hints: TorrentHints,
  info?: Record<string, unknown>
): Record<string, unknown> {
  const result: Record<string, unknown> = {}
  if (!hints.similar?.length && !hints.collections?.length) return result
  const inner = info ? readHints(info) : {}
  const similar = [...new Set(hints.similar?.map((hash) => hash.toLowerCase()))].filter(
    (hash) => !inner.similar?.includes(hash)
  )
  const collections = [...new Set(hints.collections)].filter(
    (name) => !inner.collections?.includes(name)
  )
  if (
    similar.length +
      collections.length +
      (inner.similar?.length ?? 0) +
      (inner.collections?.length ?? 0) >
      MAX_HINTS ||
    similar.some((hash) => !/^[a-f0-9]{40}$/.test(hash)) ||
    collections.some((name) => !name || text2arr(name).length > 256)
  )
    throw new Error('Invalid BEP 38 hints')
  if (similar.length) result['similar'] = similar.map(hex2arr)
  if (collections.length) result['collections'] = collections
  return result
}

class TorrentIdParser {
  readonly toMagnetURI = magnet.encode

  async decode(torrentId: TorrentInput): Promise<Instance> {
    return this.#decodeInner(torrentId)
  }

  /** Synchronous decode. Uses SHA-256 for BitTorrent v2 info hashes. */
  parseTorrentSync(torrentId: TorrentInput): Instance {
    return this.#decodeInner(torrentId)
  }

  encode(parsed: Instance): Uint8Array {
    const torrent: Record<string, unknown> = {
      info: parsed.info,
      ...encodeTorrentHints(parsed, parsed.info),
    }

    const urls = parsed.announce ?? []
    const tiers = (parsed.announceList ?? [])
      .map((tier) => tier.filter((url) => urls.includes(url)))
      .filter((tier) => tier.length)
    const listed = new Set(tiers.flat())
    for (const url of urls) if (!listed.has(url)) tiers.push([url])
    if (urls.length) torrent['announce'] = urls[0]
    if (tiers.length)
      torrent['announce-list'] = tiers.map((tier) => tier.map((url) => text2arr(url)))

    if (parsed.httpSeeds?.length) torrent['httpseeds'] = parsed.httpSeeds
    torrent['url-list'] = parsed.urlList || []

    if (parsed.private !== undefined) {
      torrent['private'] = Number(parsed.private)
    }

    if (parsed.created) {
      torrent['creation date'] = (parsed.created.getTime() / 1000) | 0
    }

    if (parsed.createdBy) {
      torrent['created by'] = parsed.createdBy
    }

    if (parsed.comment) {
      torrent['comment'] = parsed.comment
    }

    if (parsed.signatures) torrent['signatures'] = parsed.signatures
    if (parsed['piece layers']) {
      torrent['piece layers'] = binaryPieceLayers(parsed['piece layers'])
    }

    return bencode.encode(torrent)
  }

  remote(
    torrentId: string | Uint8Array | Blob,
    opts: Record<string, unknown> | ((err: Error | null, parsed?: Instance) => void),
    cb?: (err: Error | null, parsed?: Instance) => void
  ): void {
    if (typeof opts === 'function') {
      this.remote(torrentId, {}, opts)
      return
    }
    if (typeof cb !== 'function') throw new Error('second argument must be a Function')

    let parsedTorrent: Instance | undefined

    this.decode(torrentId as TorrentInput)
      .then((result) => {
        parsedTorrent = result
      })
      .catch(() => {
        // If torrent fails to parse, it could be a Blob, http/https URL or
        // filesystem path, so don't consider it an error yet.
      })
      .then(() => {
        if (parsedTorrent && (parsedTorrent.infoHash || parsedTorrent.infoHashV2)) {
          queueMicrotask(() => {
            cb!(null, parsedTorrent)
          })
        } else if (this.#isBlob(torrentId)) {
          ;(torrentId as Blob)
            .arrayBuffer()
            .then((buffer) => {
              const torrentBuf = new Uint8Array(buffer)
              return this.#parseOrThrow(torrentBuf, cb!)
            })
            .catch((err: Error) => {
              cb!(new Error(`Error converting Blob: ${err.message}`))
            })
        } else if (typeof torrentId === 'string' && /^https?:/.test(torrentId)) {
          fetch(torrentId, {
            headers: {
              'user-agent': 'Z-Torrent (https://github.com/webtorrent/webtorrent)',
              ...(opts['headers'] as Record<string, string> | undefined),
            },
            signal: AbortSignal.timeout(30 * 1000),
            ...opts,
          } as Parameters<typeof fetch>[1])
            .then((res) => res.arrayBuffer())
            .then((buffer) => {
              const torrentBuf = new Uint8Array(buffer)
              return this.#parseOrThrow(torrentBuf, cb!)
            })
            .catch((err: Error) => {
              cb!(new Error(`Error downloading torrent: ${err.message}`))
            })
        } else if (typeof torrentId === 'string' && torrentId.length > 0) {
          import('node:fs')
            .then((fs) => {
              if (typeof fs.readFile === 'function') {
                fs.readFile(torrentId, (err: Error | null, torrentBuf: Buffer) => {
                  if (err) {
                    cb!(new Error('Invalid torrent identifier'))
                    return
                  }
                  void this.#parseOrThrow(torrentBuf, cb!)
                })
              } else {
                cb!(new Error('Invalid torrent identifier'))
              }
            })
            .catch(() => cb!(new Error('Invalid torrent identifier')))
        } else {
          queueMicrotask(() => {
            cb!(new Error('Invalid torrent identifier'))
          })
        }
      })
      .catch((error: unknown) => cb(error instanceof Error ? error : new Error(String(error))))
  }

  async #parseOrThrow(
    torrentBuf: Uint8Array,
    cb: (err: Error | null, parsed?: Instance) => void
  ): Promise<void> {
    try {
      const parsedTorrent = await this.decode(torrentBuf)
      if (parsedTorrent && (parsedTorrent.infoHash || parsedTorrent.infoHashV2)) {
        cb(null, parsedTorrent)
      } else {
        cb(new Error('Invalid torrent identifier'))
      }
    } catch (err) {
      cb(err as Error)
    }
  }

  #sha256BencodedInfo(infoBufferEncoded: Uint8Array): Uint8Array {
    return sha256(infoBufferEncoded)
  }

  #decodeInner(torrentId: TorrentInput): Instance {
    if (typeof torrentId === 'string' && /^(stream-)?magnet:/.test(torrentId)) {
      const torrentObj = magnet.decode(torrentId)

      if (!torrentObj.infoHash && !torrentObj.infoHashV2) {
        throw new Error('Invalid torrent identifier')
      }

      return torrentObj as Instance
    } else if (
      typeof torrentId === 'string' &&
      (/^[a-f0-9]{40}$/i.test(torrentId) || /^[a-z2-7]{32}$/i.test(torrentId))
    ) {
      return magnet.decode(`magnet:?xt=urn:btih:${torrentId}`) as Instance
    } else if (typeof torrentId === 'string' && /^[a-f0-9]{64}$/i.test(torrentId)) {
      return magnet.decode(`magnet:?xt=urn:btmh:1220${torrentId}`) as Instance
    } else if (ArrayBuffer.isView(torrentId) && torrentId.length === 20) {
      return magnet.decode(`magnet:?xt=urn:btih:${arr2hex(torrentId as Uint8Array)}`) as Instance
    } else if (ArrayBuffer.isView(torrentId) && torrentId.length === 32) {
      return magnet.decode(
        `magnet:?xt=urn:btmh:1220${arr2hex(torrentId as Uint8Array)}`
      ) as Instance
    } else if (ArrayBuffer.isView(torrentId)) {
      return this.#decodeTorrentFile(torrentId as Uint8Array)
    } else if (
      torrentId &&
      typeof torrentId === 'object' &&
      ('infoHash' in torrentId || 'infoHashV2' in torrentId)
    ) {
      const { announce } = torrentId
      const result: Instance = {
        ...torrentId,
        announce: typeof announce === 'string' ? (announce ? [announce] : []) : (announce ?? []),
      }
      if (result.infoHash) {
        result.infoHash = result.infoHash.toLowerCase()
      }
      if (result.infoHashV2) result.infoHashV2 = result.infoHashV2.toLowerCase()
      if (!result.urlList) result.urlList = []

      return result
    } else {
      throw new Error('Invalid torrent identifier')
    }
  }

  /** BEP 9 omits the top-level piece layers. Never use this for full metainfo. */
  decodeMetadata(bytes: Uint8Array): Instance {
    return this.#decodeTorrentFile(bytes, true)
  }

  #decodeTorrentFile(
    torrent: Uint8Array | Record<string, unknown>,
    metadataOnly = false
  ): Instance {
    if (ArrayBuffer.isView(torrent)) {
      // @ts-expect-error bencode.decode accepts Uint8Array at runtime; @types/bencode is outdated
      torrent = bencode.decode(torrent) as Record<string, unknown>
    }

    const torrentObj = torrent as Record<string, unknown>
    const info = torrentObj['info'] as Record<string, unknown>

    this.#ensure(info, 'info')
    this.#ensure(info['name.utf-8'] || info['name'], 'info.name')
    this.#ensure(info['piece length'], "info['piece length']")

    const hasV1Structure = !!(info['pieces'] || info['files'] || typeof info['length'] === 'number')
    const hasV2Structure = !!info['file tree']

    if (hasV2Structure) {
      this.#ensure(info['file tree'], "info['file tree']")
      if (!metadataOnly) this.#ensure(torrentObj['piece layers'], "'piece layers'")
      this.#ensure(info['meta version'] === 2, "info['meta version'] must be 2 for BitTorrent v2")
      const size = info['piece length'] as number
      if (
        !Number.isSafeInteger(size) ||
        size < BEP52_BLOCK_SIZE ||
        !Number.isInteger(Math.log2(size))
      ) {
        throw new Error('Invalid v2 piece length')
      }
    }

    if (hasV1Structure) this.#ensure(info['pieces'], 'info.pieces')

    const result: Instance = {
      info: info as NonNullable<Instance['info']>,
      infoBuffer: bencode.encode(info),
      ...readHints(info, torrentObj),
      name: arr2text((info['name.utf-8'] || info['name']) as Uint8Array),
      announce: [],
    }

    if (torrentObj['signatures'])
      result.signatures = torrentObj['signatures'] as NonNullable<Instance['signatures']>
    const infoBufferEncoded = result.infoBuffer!

    if (hasV1Structure) {
      result.infoHashBuffer = sha1(
        infoBufferEncoded instanceof Uint8Array
          ? infoBufferEncoded
          : new Uint8Array(infoBufferEncoded)
      )
      result.infoHash = arr2hex(result.infoHashBuffer!)
    }

    if (hasV2Structure) {
      const enc =
        infoBufferEncoded instanceof Uint8Array
          ? infoBufferEncoded
          : new Uint8Array(infoBufferEncoded)
      result.infoHashV2Buffer = this.#sha256BencodedInfo(enc)
      result.infoHashV2 = arr2hex(result.infoHashV2Buffer!)
    }

    if (hasV1Structure && hasV2Structure) {
      result.version = 'hybrid'
    } else if (hasV2Structure) {
      result.version = 'v2'
    } else {
      result.version = 'v1'
    }

    if (info['private'] !== undefined) result.private = !!info['private']

    if (torrentObj['creation date'])
      result.created = new Date((torrentObj['creation date'] as number) * 1000)
    if (torrentObj['created by'])
      result.createdBy = arr2text(torrentObj['created by'] as Uint8Array)

    if (ArrayBuffer.isView(torrentObj['comment']))
      result.comment = arr2text(torrentObj['comment'] as Uint8Array)

    if (
      Array.isArray(torrentObj['announce-list']) &&
      (torrentObj['announce-list'] as unknown[]).length > 0
    ) {
      result.announceList = (torrentObj['announce-list'] as Uint8Array[][]).map((tier) =>
        tier.map((url) => arr2text(url))
      )
      result.announce = result.announceList.flat()
    } else if (torrentObj['announce']) {
      result.announce!.push(arr2text(torrentObj['announce'] as Uint8Array))
    }

    if (ArrayBuffer.isView(torrentObj['url-list'])) {
      torrentObj['url-list'] =
        (torrentObj['url-list'] as Uint8Array).length > 0 ? [torrentObj['url-list']] : []
    }
    result.urlList = ((torrentObj['url-list'] || []) as Uint8Array[]).map((url) => arr2text(url))

    result.announce = Array.from(new Set(result.announce))
    if (Array.isArray(torrentObj['httpseeds'])) {
      result.httpSeeds = Array.from(
        new Set(
          torrentObj['httpseeds']
            .filter((url): url is Uint8Array => url instanceof Uint8Array)
            .map((url) => arr2text(url))
        )
      )
    }
    result.urlList = Array.from(new Set(result.urlList))

    let sum = 0
    let files: Array<Record<string, unknown>>

    if (hasV2Structure) {
      result.v2FileLayout = this.#buildV2FileLayout(
        info['file tree'] as FileTree,
        info['piece length'] as number
      )
    }

    if (result.version === 'v2') {
      const layout = result.v2FileLayout!
      files = layout.map(({ path }) => ({
        path: layout.length === 1 && path.length === 1 && path[0] === result.name ? [] : path,
      }))
    } else {
      files = (info['files'] || [info]) as Array<Record<string, unknown>>
    }

    result.files = files.map((file, index) => {
      const properties =
        result.version === 'v2' ? result.v2FileLayout![index]! : fileProperties(file)
      const { length, attr, attributes } = properties
      if (info['files'] && !attr?.includes('p'))
        this.#ensure(file['path.utf-8'] || file['path'], 'info.files[0].path')
      const pathParts = ((file['path.utf-8'] || file['path'] || []) as (string | Uint8Array)[]).map(
        (p) => (ArrayBuffer.isView(p) ? arr2text(p as Uint8Array) : (p as string))
      )
      const parts = [result.name as string, ...pathParts]
      sum += length
      if (!Number.isSafeInteger(sum)) throw new Error('Invalid torrent length')
      const name = parts[parts.length - 1]!
      const out: NonNullable<Instance['files']>[number] = {
        path: parts.join('/'),
        name,
        length,
        offset: result.version === 'v2' ? result.v2FileLayout![index]!.byteOffset : sum - length,
      }
      if (attr) out.attr = attr
      if (attributes) out.attributes = attributes
      return out
    })

    if (!result.files.some((f) => !f.attr?.includes('p'))) throw new Error('No payload files')
    result.length = sum

    const lastFile = result.files[result.files.length - 1]!

    result.pieceLength = info['piece length'] as number
    result.lastPieceLength =
      (lastFile.offset + lastFile.length) % result.pieceLength || result.pieceLength

    if (info['pieces']) {
      result.pieces = this.#splitPieces(info['pieces'] as Uint8Array)
    }

    if (result.version === 'hybrid') {
      const layout = result.v2FileLayout!
      let index = 0
      for (const file of result.files) {
        if (file.attr?.includes('p')) {
          if (
            file.length !==
            (result.pieceLength - (file.offset % result.pieceLength)) % result.pieceLength
          )
            throw new Error('Invalid hybrid padding')
          continue
        }
        const v2 = layout[index++]
        const v1Attrs = file.attributes
        const v2Attrs = v2?.attributes
        if ((v1Attrs?.symlink ?? null) !== (v2Attrs?.symlink ?? null))
          throw new Error('Conflicting hybrid symlink')
        if (v2Attrs) {
          file.attributes = {
            hidden: v2Attrs.hidden || !!v1Attrs?.hidden,
            executable: v2Attrs.executable || !!v1Attrs?.executable,
            sha1: v2Attrs.sha1 ?? v1Attrs?.sha1 ?? null,
            symlink: v2Attrs.symlink,
          }
        }
        const path = info['files'] ? result.name + '/' + v2?.displayPath : v2?.displayPath
        if (!v2 || file.length !== v2.length || file.offset !== v2.byteOffset || file.path !== path)
          throw new Error('Hybrid file layouts do not match')
      }
      if (index !== layout.length || result.pieces?.length !== Math.ceil(sum / result.pieceLength))
        throw new Error('Hybrid file layouts do not match')
    }

    if (result.files.some((file) => file.attributes?.symlink)) {
      const targets = new Set(
        result.files
          .filter((file) => !file.attributes?.symlink && !file.attr?.includes('p'))
          .map((file) => file.path)
      )
      for (const file of result.files) {
        const target = file.attributes?.symlink
        if (target && !targets.has(result.name + '/' + target))
          throw new Error('Symlink must target a regular torrent file')
      }
    }

    if (info['bep49'] !== undefined) result.feed = parseFeed(info['bep49'], result)

    if (torrentObj['piece layers']) {
      result['piece layers'] = torrentObj['piece layers'] as Record<string, Uint8Array>
      this.#attachV2PieceLayout(result, torrentObj['piece layers'] as Record<string, Uint8Array>)
    }

    return result
  }

  /** Split BEP 52 `piece layers` blob into 32-byte layer hashes; index by `pieces root` hex. */
  #attachV2PieceLayout(result: Instance, pieceLayers: Record<string, Uint8Array>): void {
    const byHex: Record<string, Uint8Array[]> = {}
    for (const [key, buf] of Object.entries(pieceLayers)) {
      const rootHex = arr2hex(pieceLayerRoot(key))
      const u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf as ArrayBuffer)
      if (u8.length % 32 !== 0) {
        throw new Error(
          `Invalid piece layers length for root ${rootHex.slice(0, 8)}…: expected multiple of 32 bytes, got ${u8.length}`
        )
      }
      const hashes: Uint8Array[] = []
      for (let i = 0; i < u8.length; i += 32) {
        hashes.push(u8.subarray(i, i + 32))
      }
      byHex[rootHex] = hashes
    }
    const pieceLength = result.pieceLength!
    const checked = new Set<string>()
    for (const file of result.v2FileLayout ?? []) {
      if (file.length === 0) continue
      const root = file.piecesRootHex
      if (!root) throw new Error('Missing v2 pieces root')
      const hashes = byHex[root]
      if (file.length <= pieceLength) {
        if (hashes) throw new Error('Unexpected piece layer for single-piece file')
        continue
      }
      if (hashes?.length !== Math.ceil(file.length / pieceLength)) {
        throw new Error('Missing or incomplete v2 piece layer')
      }
      if (!checked.has(root) && arr2hex(fileRootFromPieceLayer(hashes, pieceLength)) !== root) {
        throw new Error('Piece layer does not match v2 pieces root')
      }
      checked.add(root)
    }
    result.pieceLayersByRootHex = byHex
  }

  #collectV2FilesFromTree(
    tree: FileTree,
    prefix: string[] = []
  ): Omit<V2FileLayoutEntry, 'byteOffset' | 'startPiece' | 'endPiece'>[] {
    const names = Object.keys(tree).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))
    const out: Omit<V2FileLayoutEntry, 'byteOffset' | 'startPiece' | 'endPiece'>[] = []
    for (const name of names) {
      const node = tree[name] as FileTree | FileTreeEntry
      if (!node || typeof node !== 'object') continue
      const emptyMeta = (node as Record<string, unknown>)[''] as Record<string, unknown> | undefined
      if (emptyMeta) {
        const properties = fileProperties(emptyMeta)
        if (properties.attr?.includes('p')) throw new Error('Unexpected padding in v2 file tree')
        const pr = emptyMeta['pieces root'] as Uint8Array | undefined
        const root =
          pr && (pr instanceof Uint8Array || ArrayBuffer.isView(pr))
            ? new Uint8Array(pr.buffer, pr.byteOffset, pr.byteLength)
            : undefined
        const path = [...prefix, name]
        out.push({
          path,
          displayPath: path.join('/'),
          ...properties,
          ...(root?.length === 32 ? { piecesRoot: root, piecesRootHex: arr2hex(root) } : {}),
        })
      } else {
        out.push(...this.#collectV2FilesFromTree(node as FileTree, [...prefix, name]))
      }
    }
    return out
  }

  #alignUp(offset: number, align: number): number {
    if (align <= 0) return offset
    const m = offset % align
    return m === 0 ? offset : offset + (align - m)
  }

  #buildV2FileLayout(fileTree: FileTree, pieceLength: number): V2FileLayoutEntry[] {
    const raw = this.#collectV2FilesFromTree(fileTree)
    let cursor = 0
    const layout: V2FileLayoutEntry[] = []
    for (const f of raw) {
      const startPiece = (cursor / pieceLength) | 0
      const endPiece = f.length === 0 ? startPiece : ((cursor + f.length - 1) / pieceLength) | 0
      layout.push({
        ...f,
        byteOffset: cursor,
        startPiece,
        endPiece,
      })
      cursor += f.length
      cursor = this.#alignUp(cursor, pieceLength)
    }
    return layout
  }

  #isBlob(obj: unknown): boolean {
    return typeof Blob !== 'undefined' && obj instanceof Blob
  }

  #splitPieces(buf: Uint8Array): string[] {
    const pieces: string[] = []
    for (let i = 0; i < buf.length; i += 20) {
      pieces.push(arr2hex(buf.slice(i, i + 20)))
    }
    return pieces
  }

  #ensure(bool: unknown, fieldName: string): void {
    if (!bool) throw new Error(`Torrent is missing required field: ${fieldName}`)
  }
}

const parser = new TorrentIdParser()

export const parseTorrentMetadata = (bytes: Uint8Array): Instance => parser.decodeMetadata(bytes)

const parse = {
  decode: (id: TorrentInput) => parser.decode(id),
  encode: (parsed: Instance) => parser.encode(parsed),
  remote: (
    torrentId: string | Uint8Array | Blob,
    opts: Record<string, unknown> | ((err: Error | null, parsed?: Instance) => void),
    cb?: (err: Error | null, parsed?: Instance) => void
  ) => parser.remote(torrentId, opts, cb),
  toMagnetURI: parser.toMagnetURI,
}

/** @deprecated Prefer `parse.decode` */
const parseTorrent = (id: TorrentInput) => parser.decode(id)
const parseTorrentSync = (id: TorrentInput) => parser.parseTorrentSync(id)
const toTorrentFile = (parsed: Instance) => parser.encode(parsed)
const toMagnetURI = parser.toMagnetURI
const decode = parseTorrent
const encode = toTorrentFile
const remote = (
  torrentId: string | Uint8Array | Blob,
  opts: Record<string, unknown> | ((err: Error | null, parsed?: Instance) => void),
  cb?: (err: Error | null, parsed?: Instance) => void
) => parser.remote(torrentId, opts, cb)

export { parse, parseTorrent, parseTorrentSync, toTorrentFile, toMagnetURI, remote, decode, encode }
export { parseUpdateSource } from './update.js'
export type { FileAttributes, TorrentFeed, TorrentHints } from './types.js'
export type { Instance, V2FileLayoutEntry }
