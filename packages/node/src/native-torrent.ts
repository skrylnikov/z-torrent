import { EventEmitter } from 'node:events'
import { isIP } from 'node:net'
import { basename, join } from 'node:path'

import type { NativeClient } from './native-client.js'
import { NativeFile, type NativeEntry } from './native-file.js'

export interface Summary {
  feed?: {
    items: number[]
    archive: boolean
    archive_next: string | null
    prev: string | null
    source: string | null
  }
  id: number
  hash: string
  hash_v2?: string
  name: string
  version: 'v1' | 'v2' | 'hybrid'
  stats: {
    state: string
    error: string | null
    finished: boolean
    partial_seed?: boolean
    super_seed?: boolean
    progress_bytes: number
    total_bytes: number
    uploaded_bytes: number
    reused_bytes?: number
    received_bytes: number
    file_progress: number[]
    download_bps: number
    upload_bps: number
    num_peers: number
    eta_seconds: number | null
    ratio: number
  }
}

interface Status extends Summary {
  folder: string
  files: NativeEntry[]
  magnet: string
  piece_length: number
  private: boolean
}

function endpoint(address: string): string | undefined {
  const match = /^(?:\[([^\]]+)\]|([^:]+)):(\d+)$/.exec(address)
  if (!match?.[3] || +match[3] < 1 || +match[3] > 65535) return
  const host = match[1] ?? match[2]
  if (host === 'localhost') return '127.0.0.1:' + match[3]
  return host && isIP(host) ? address : undefined
}

/** Event-driven view of a torrent owned by a native session. */
export class NativeTorrent extends EventEmitter {
  id?: number
  infoHash = ''
  infoHashV2 = ''
  version: Summary['version'] = 'v1'
  feed?: Summary['feed']
  magnetURI = ''
  torrentFile: Uint8Array | null = null
  name = ''
  length = 0
  pieceLength = 0
  files: NativeFile[] = []
  ready = false
  partialSeed = false
  superSeed = false
  destroyed = false
  paused = false
  done = false
  private = false
  /** Verified file bytes reused locally at registration, excluding padding. */
  reusedBytes = 0
  downloaded = 0
  received = 0
  uploaded = 0
  downloadSpeed = 0
  uploadSpeed = 0
  timeRemaining = Infinity
  numPeers = 0
  ratio = 0
  readonly pendingPeers = new Set<string>()
  #changes = Promise.resolve()
  #lastError: string | null = null

  constructor(readonly client: NativeClient) {
    super()
  }

  get progress(): number {
    return this.length ? this.downloaded / this.length : 0
  }

  /** @internal */
  async initialize(
    id: number,
    seeded: boolean,
    callback?: (torrent: NativeTorrent) => void
  ): Promise<void> {
    this.id = id
    const [status, meta] = await Promise.all([
      this.client.session.call<Status>({ op: 'status', id }),
      this.client.session.call<Uint8Array>({ op: 'metainfo', id }),
    ])
    if (this.destroyed) return
    const announced = !!this.infoHash
    this.infoHash = status.hash
    this.infoHashV2 = status.hash_v2 ?? ''
    this.name = status.name
    this.private = status.private
    this.version = status.version
    this.magnetURI = status.magnet
    this.torrentFile = meta
    this.length = status.stats.total_bytes
    this.feed = status.feed
    this.pieceLength = status.piece_length
    this.files = status.files.map(
      (file, i) =>
        new NativeFile(this, i, {
          ...file,
          path:
            basename(status.folder) === status.name &&
            (file.path !== status.name || status.files.length > 1)
              ? join(status.name, file.path)
              : file.path,
        })
    )
    if (!announced) this.emit('infoHash', this.infoHash)
    if (this.destroyed) return
    this.emit('metadata')
    if (this.destroyed) return
    this.update(status.stats, false)
    this.ready = true
    if (!seeded) callback?.(this)
    this.emit('ready')
    this.client.emit('torrent', this)
    if (seeded) {
      callback?.(this)
      this.emit('seed')
      this.client.emit('seed', this)
    }
    queueMicrotask(() => {
      if (!this.destroyed) this.update(status.stats)
    })
  }

  /** @internal */
  update(stats: Summary['stats'], notify = true): void {
    const down = stats.received_bytes - this.received
    const up = stats.uploaded_bytes - this.uploaded
    this.paused = stats.state === 'paused'
    this.partialSeed = stats.partial_seed === true
    this.superSeed = stats.super_seed === true
    this.reusedBytes = stats.reused_bytes ?? 0
    this.received = stats.received_bytes
    this.uploaded = stats.uploaded_bytes
    this.downloaded = stats.progress_bytes
    this.uploadSpeed = stats.upload_bps
    this.downloadSpeed = stats.download_bps
    this.numPeers = stats.num_peers
    this.timeRemaining = stats.eta_seconds == null ? Infinity : stats.eta_seconds * 1000
    this.ratio = stats.ratio
    for (const [i, file] of this.files.entries()) {
      const downloaded = stats.file_progress[i]
      if (downloaded === undefined) continue
      file.downloaded = downloaded
      if (downloaded < file.length) file.done = false
      if (notify && !file.done && file.downloaded === file.length) {
        file.done = true
        file.emit('done')
      }
    }
    if (!notify) return
    if (down > 0) {
      this.emit('download', down)
      this.client.emit('download', down)
    }
    if (up > 0) {
      this.emit('upload', up)
      this.client.emit('upload', up)
    }
    if (stats.error && stats.error !== this.#lastError) this.fail(new Error(stats.error))
    this.#lastError = stats.error
    const finished = !this.done && stats.finished
    this.done = stats.finished
    if (finished) this.emit('done')
  }

  /** @internal */
  fail(error: unknown): void {
    if (this.destroyed) return
    const target = this.listenerCount('error') ? this : this.client
    target.emit('error', error instanceof Error ? error : new Error(String(error)))
  }

  private change(op: string, fields: Record<string, unknown> = {}): void {
    if (this.destroyed || this.id === undefined) throw new Error('Torrent is not active')
    this.#changes = this.#changes
      .then(async () => {
        if (!this.destroyed) await this.client.session.call({ op, id: this.id, ...fields })
      })
      .catch((error: unknown) => this.fail(error))
  }

  /** Wait for queued control operations before reading. */
  /** Return verified metainfo for one BEP 49 file index, suitable for client.add(). */
  async feedItem(file: number): Promise<Uint8Array> {
    if (!this.ready || this.destroyed) throw new Error('Torrent is not ready')
    return this.client.session.call({ op: 'feed_item', id: this.id, file })
  }

  async read(file: number, offset: number, length: number): Promise<Uint8Array> {
    await this.#changes
    if (this.destroyed) throw new Error('Torrent is destroyed')
    return this.client.session.call({ op: 'read', id: this.id, file, offset, length })
  }

  addPeer(address: string): boolean {
    const addr = endpoint(address)
    if (!addr || this.destroyed || this.pendingPeers.has(addr)) return false
    this.pendingPeers.add(addr)
    if (this.id !== undefined) this.change('add_peer', { addr })
    return true
  }
  removePeer(address: string): void {
    const addr = endpoint(address)
    if (!addr) return
    this.pendingPeers.delete(addr)
    if (this.id !== undefined) this.change('remove_peer', { addr })
  }
  pause(): void {
    if (!this.paused) {
      this.change('pause')
      this.paused = true
    }
  }
  resume(): void {
    if (this.paused) {
      this.change('resume')
      this.paused = false
    }
  }
  select(start: number, end: number, priority = 0): void {
    this.change('select_pieces', { start, end, priority })
    this.done = false
  }
  deselect(start: number, end: number): void {
    this.change('deselect_pieces', { start, end })
  }
  /** Withdraw a verified piece without deleting its stored bytes. */
  invalidatePiece(index: number): void {
    this.change('invalidate_piece', { index })
  }
  critical(start: number, end: number): void {
    this.change('critical', { start, end })
  }
  destroy(callback?: () => void): void {
    void this.client.remove(this, callback).catch((err: unknown) => this.fail(err))
  }
}
