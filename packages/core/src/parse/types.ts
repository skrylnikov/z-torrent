export interface FileAttributes {
  hidden: boolean
  executable: boolean
  sha1: string | null
  symlink: string | null
}

interface FileProperties {
  attr?: string
  attributes?: FileAttributes
}

export interface FileTreeEntry {
  length: number
  'path.utf-8'?: Uint8Array[]
  path?: Uint8Array[]
  attr?: string
  [key: string]: unknown
}

export interface FileTree {
  [name: string]: FileTreeEntry | FileTree
}

/** One file’s layout in BEP 52 piece address space (piece-aligned). */
export interface V2FileLayoutEntry extends FileProperties {
  /** Path segments under torrent name (UTF-8 file names as in `file tree`) */
  path: string[]
  displayPath: string
  length: number
  /** Byte offset in the global v2 payload (piece-aligned) */
  byteOffset: number
  /** Inclusive first piece index for this file */
  startPiece: number
  /** Inclusive last piece index for this file */
  endPiece: number
  /** 32-byte `pieces root` when file is non-empty */
  piecesRoot?: Uint8Array
  piecesRootHex?: string
}

export interface TorrentHints {
  /** BEP 38 related 20-byte info hashes, in hexadecimal. */
  similar?: string[]
  /** BEP 38 case-sensitive collection identifiers. */
  collections?: string[]
}

/** BEP 49 item indices address torrent.files, excluding padding. */
export interface TorrentFeed {
  items: number[]
  archive: boolean
  archive_next: string | null
  prev: string | null
  source: string | null
}

export interface Instance extends TorrentHints {
  feed?: TorrentFeed
  info?: {
    'name.utf-8'?: Uint8Array
    name: Uint8Array
    'piece length': number
    bep49?: Record<string, unknown>
    similar?: Uint8Array[]
    collections?: Uint8Array[]
    originator?: Uint8Array
    'update-url'?: Uint8Array
    pieces?: Uint8Array
    private?: number
    files?: Array<{
      length: number
      sha1?: Uint8Array
      'path.utf-8'?: Uint8Array[]
      path?: Uint8Array[]
    }>
    'file tree'?: FileTree
    length?: number
    'meta version'?: number
  }
  /** BEP 35 records preserved for re-encoding. Parsing does not establish trust. */
  signatures?: Record<
    string,
    { certificate?: Uint8Array; signature: Uint8Array; info?: Record<string, unknown> }
  >
  'piece layers'?: Record<string, Uint8Array>
  infoBuffer?: Uint8Array
  infoHash?: string
  infoHashBuffer?: Uint8Array
  infoHashV2?: string
  infoHashV2Buffer?: Uint8Array
  version?: 'v1' | 'v2' | 'hybrid'
  name?: string
  private?: boolean
  created?: Date
  createdBy?: string
  comment?: string
  announce?: string[]
  announceList?: string[][]
  /** BEP 17 piece endpoints. */
  httpSeeds?: string[]
  urlList?: string[]
  files?: Array<
    FileProperties & {
      path: string
      name: string
      length: number
      offset: number
    }
  >
  length?: number
  pieceLength?: number
  lastPieceLength?: number
  pieces?: string[]
  /**
   * BEP 52: `piece layers` values split into 32-byte hashes.
   * Keys are hex-encoded `pieces root` (64 hex chars).
   */
  pieceLayersByRootHex?: Record<string, Uint8Array[]>
  /** Per-file piece mapping and roots when `file tree` is present */
  v2FileLayout?: V2FileLayoutEntry[]
}
