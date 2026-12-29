import type { Instance } from '../parse/index.js'
import type { IPSet } from '../utils/index.js'
import type { TorrentDestroyOpts, TrackerOpts } from '../client-types.js'
import type {
  ChunkStore,
  ChunkStoreConstructor,
  DHTInstance,
  PlatformAdapter,
} from '../interfaces.js'
import type { ThrottleGroups } from './peer.js'
import type { Torrent } from './torrent.js'

export interface TorrentOpts {
  announce?: string[]
  /** BEP 17 piece endpoints. */
  httpSeeds?: string[]
  urlList?: string[]
  path?: string
  addUID?: boolean
  rootDir?: FileSystemDirectoryHandle | null
  skipVerify?: boolean
  bitfield?: Uint8Array | ArrayLike<number>
  store?: ChunkStoreConstructor
  preloadedStore?: ChunkStore
  storeCacheSlots?: number
  destroyStoreOnDestroy?: boolean
  storeOpts?: Record<string, unknown>
  /** BEP 16 initial distribution for a complete seed with cooperating downloaders. */
  superSeed?: boolean
  alwaysChokeSeeders?: boolean
  getAnnounceOpts?: () => Record<string, unknown>
  private?: boolean
  strategy?: 'rarest' | 'sequential'
  /** JS file iterator consumption in bytes per second. Enables rolling 10 s and 60 s priorities. */
  playbackBps?: number
  maxWebConns?: number
  uploads?: number | false
  noPeersIntervalTime?: number
  deselect?: boolean
  paused?: boolean
  fileModtimes?: number[]
}

export interface ParsedTorrent extends Instance {
  xs?: string | string[]
}

export interface ZTorrentClient {
  torrents?: readonly Torrent[]
  resolveUpdate?(uri: string): Promise<{ magnet: string }>
  platform: PlatformAdapter
  peerId: string
  address?(): { address: string; port: number } | null
  torrentPort: number
  maxConns: number
  adaptivePeers?: boolean
  peerPool?: import('./peer-budget.js').PeerPool
  downloadLimit?: number
  secure?: boolean
  utp: boolean
  throttleGroups: ThrottleGroups
  dht?: DHTInstance | null
  tracker?: boolean | TrackerOpts
  lsd?: boolean
  utPex?: boolean
  enableWebSeeds?: boolean
  seedOutgoingConnections?: boolean
  httpServer?: { pathname: string } | null
  debugId: string
  recordDownload: (bytes?: number) => number
  recordUpload: (bytes?: number) => number
  removeTorrentFromClient: (
    torrent: Torrent,
    opts?: TorrentDestroyOpts | null | (() => void),
    cb?: () => void
  ) => void
  blocked?: IPSet | null
  listening: boolean
  on: (event: string, fn: (...args: unknown[]) => void) => void
  once: (event: string, fn: (...args: unknown[]) => void) => void
  emit: (event: string, ...args: unknown[]) => boolean
}
