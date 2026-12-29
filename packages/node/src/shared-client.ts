import type { File, Torrent, TorrentOpts } from '@z-torrent/core'

import type { SeedOpts, ZTorrent } from './index.js'

interface CommonEvents {
  error: [error: Error]
  warning: [error: Error]
  ready: []
  close: []
  done: []
  download: [bytes: number]
  upload: [bytes: number]
}

interface Events<T extends CommonEvents = CommonEvents> {
  on<K extends keyof T & string>(
    event: K,
    listener: (...args: T[K] extends unknown[] ? T[K] : never) => void
  ): this
  once<K extends keyof T & string>(
    event: K,
    listener: (...args: T[K] extends unknown[] ? T[K] : never) => void
  ): this
  off<K extends keyof T & string>(
    event: K,
    listener: (...args: T[K] extends unknown[] ? T[K] : never) => void
  ): this
}

interface TorrentEvents extends CommonEvents {
  infoHash: [hash: string]
  metadata: []
  seed: []
}

interface ClientEvents extends CommonEvents {
  listening: []
  add: [torrent: ClientTorrent]
  torrent: [torrent: ClientTorrent]
  remove: [torrent: ClientTorrent]
  seed: [torrent: ClientTorrent]
}

/** File operations supported by either engine. Byte ranges use inclusive ends. */
export interface ClientFile
  extends
    Events,
    Pick<
      File,
      | 'name'
      | 'path'
      | 'length'
      | 'offset'
      | 'attributes'
      | 'size'
      | 'downloaded'
      | 'progress'
      | 'done'
      | 'select'
      | 'deselect'
      | 'arrayBuffer'
      | 'stream'
      | 'streamURL'
      | typeof Symbol.asyncIterator
    > {}

/** Shared torrent controls and live statistics, independent of the wire implementation. */
export interface ClientTorrent
  extends
    Events<TorrentEvents>,
    Pick<
      Torrent,
      | 'name'
      | 'infoHash'
      | 'infoHashV2'
      | 'length'
      | 'pieceLength'
      | 'superSeed'
      | 'version'
      | 'torrentFile'
      | 'magnetURI'
      | 'downloaded'
      | 'uploaded'
      | 'received'
      | 'reusedBytes'
      | 'feed'
      | 'feedItem'
      | 'progress'
      | 'timeRemaining'
      | 'downloadSpeed'
      | 'uploadSpeed'
      | 'ratio'
      | 'numPeers'
      | 'done'
      | 'ready'
      | 'destroyed'
      | 'paused'
      | 'pause'
      | 'resume'
      | 'critical'
      | 'deselect'
    > {
  readonly files: ClientFile[]
  addPeer(address: string): boolean
  removePeer(address: string): void
  select(start: number, end: number, priority?: number): void
  destroy(callback?: () => void): void
}

type Ready = (torrent: ClientTorrent) => void
type AddOptions = Pick<TorrentOpts, 'path' | 'strategy' | 'paused' | 'deselect' | 'urlList'>
type SeedOptions = Pick<
  SeedOpts,
  'name' | 'protocolVersion' | 'announce' | 'pieceLength' | 'urlList' | 'feed'
>

/** Portable surface when the engine is selected at runtime. */
export interface TorrentClient
  extends
    Events<ClientEvents>,
    Pick<
      ZTorrent,
      | 'ready'
      | 'destroyed'
      | 'listening'
      | 'torrentPort'
      | 'dhtPut'
      | 'stopRepublishing'
      | 'publishUpdate'
      | 'resolveUpdate'
      | 'subscribeUpdate'
      | 'dhtSample'
      | 'dhtScrape'
      | 'address'
      | 'downloadSpeed'
      | 'uploadSpeed'
      | 'ratio'
      | 'progress'
      | 'throttleDownload'
      | 'throttleUpload'
      | 'destroy'
    > {
  readonly dht: Pick<
    NonNullable<ZTorrent['dht']>,
    'readOnly' | 'subscribeItem' | 'subscribeTopic'
  > | null
  readonly engine: 'js' | 'rust'
  readonly torrents: ClientTorrent[]
  add(input: string | Uint8Array, opts?: AddOptions | Ready, callback?: Ready): ClientTorrent
  seed(input: string | Buffer, callback?: Ready): ClientTorrent
  seed(input: string | Buffer, opts: SeedOptions, callback?: Ready): ClientTorrent
  get(input: string | Uint8Array): Promise<ClientTorrent | null>
  remove(input: string | Uint8Array, callback?: () => void): Promise<void>
}
