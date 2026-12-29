import { constants } from 'node:fs'
import { lstat, mkdir, open, rmdir, unlink, type FileHandle } from 'node:fs/promises'
import path from 'node:path'

import type { ChunkStore, FileMetadata } from '@z-torrent/core'

const MAX_HANDLES = 32
type Entry = {
  reusable?: boolean
  path: string
  source?: string | undefined
  offset: number
  length: number
}
type Handle = { file: Promise<FileHandle>; users: number }
type Done = (err?: Error) => void
type Read = Parameters<ChunkStore['get']>[2]

function checkName(name: string): void {
  if (
    !name ||
    name === '.' ||
    name === '..' ||
    /[\\/\0]/.test(name) ||
    (process.platform === 'win32' &&
      (/[.: ]$|:/.test(name) || /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(name)))
  ) {
    throw new Error('Invalid torrent path component')
  }
}

function missing(error: unknown): boolean {
  return (error as NodeJS.ErrnoException).code === 'ENOENT'
}

/** Positional file I/O for the layouts supplied by Torrent. */
export default class FileStore implements ChunkStore {
  readonly chunkLength: number
  readonly #length: number
  readonly #root: string
  readonly #files: Entry[] = []
  readonly #handles = new Map<string, Handle>()
  readonly #directories = new Map<string, Promise<void>>()
  readonly #waiting: Array<() => void> = []
  readonly #pending = new Set<Promise<unknown>>()
  readonly #uid: string
  #closed = false

  constructor(chunkLength: number, opts: Record<string, unknown>) {
    const { path: root, files, length, addUID, name } = opts
    if (
      typeof root !== 'string' ||
      !root ||
      !Array.isArray(files) ||
      typeof length !== 'number' ||
      !Number.isSafeInteger(length) ||
      length < 0 ||
      !Number.isSafeInteger(chunkLength) ||
      chunkLength <= 0
    )
      throw new Error('Invalid torrent layout')
    this.chunkLength = chunkLength
    this.#length = length
    this.#root = path.resolve(root)
    this.#uid = addUID ? String(name) : ''
    if (addUID) checkName(this.#uid)
    const seedPaths = opts['seedPaths'] as string[] | undefined
    const paths = new Set<string>()
    let end = 0
    for (const file of files as FileMetadata[]) {
      const { offset, length } = file
      if (
        !Number.isSafeInteger(offset) ||
        offset < end ||
        !Number.isSafeInteger(length) ||
        length < 0 ||
        (length > 0 && offset + length > this.#length)
      )
        throw new Error('Invalid torrent file range')
      end = offset + length
      if (file.attr?.includes('p') || file.attributes?.symlink) continue
      const parts = file.path.split('/')
      // Preserve basename normalization for downloads made by fs-chunk-store.
      const base = parts.pop()!
      checkName(base)
      // oxlint-disable-next-line no-control-regex -- strip ASCII control bytes from filenames
      parts.push(base.replace(/[<>:"|?*\x00-\x1f]/g, ''))
      for (const part of parts) checkName(part)
      const filename = path.join(this.#uid, ...parts)
      const key = process.platform === 'linux' ? filename : filename.normalize().toLowerCase()
      if (paths.has(key)) throw new Error('Duplicate torrent file path')
      paths.add(key)
      this.#files.push({ path: filename, source: seedPaths?.[this.#files.length], offset, length })
    }
  }

  prepareEmptyFiles(): Promise<void> {
    const task = this.#createEmptyFiles()
    this.#pending.add(task)
    return task.finally(() => this.#pending.delete(task))
  }

  async #createEmptyFiles(): Promise<void> {
    for (const file of this.#files) {
      if (this.#closed) return
      if (file.length || file.source) continue
      const filename = await this.#target(file.path, true)
      try {
        await (await open(filename, 'wx')).close()
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error
        if (!(await lstat(filename)).isFile()) throw new Error('Unsafe torrent file')
      }
    }
  }

  async #checkDirectory(relative: string, create: boolean): Promise<void> {
    let dir = this.#root
    const parts = relative === '.' ? [] : relative.split(path.sep)
    if (create && !parts.length) await mkdir(dir, { recursive: true })
    for (const part of parts) {
      const parent = dir
      dir = path.join(dir, part)
      let stat
      try {
        stat = await lstat(dir)
      } catch (error) {
        if (!create || !missing(error)) throw error
        if (parent === this.#root) await mkdir(parent, { recursive: true })
        try {
          await mkdir(dir)
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error
        }
        stat = await lstat(dir)
      }
      if (!stat.isDirectory()) throw new Error('Unsafe torrent directory')
    }
  }

  async #target(relative: string, create: boolean): Promise<string> {
    const dir = path.dirname(relative)
    const key = (create ? 'w:' : 'r:') + dir
    // Share only in-flight checks so a later open detects a replaced directory.
    let check = this.#directories.get(key)
    if (!check) {
      check = this.#checkDirectory(dir, create).finally(() => this.#directories.delete(key))
      this.#directories.set(key, check)
    }
    await check
    const filename = path.join(this.#root, relative)
    if (!constants.O_NOFOLLOW) {
      try {
        if (!(await lstat(filename)).isFile()) throw new Error('Unsafe torrent file')
      } catch (error) {
        if (!create || !missing(error)) throw error
      }
    }
    return filename
  }

  async #open(entry: Entry, write: boolean, previous?: Handle): Promise<FileHandle> {
    // Only explicit local seeds may read resolved sources. Writes stay under the download root.
    const target =
      !write && entry.source ? Promise.resolve(entry.source) : this.#target(entry.path, write)
    if (previous) {
      const [, closed] = await Promise.allSettled([
        target,
        previous.file.then((file) => file.close()),
      ])
      if (closed.status === 'rejected') throw closed.reason
    }
    const filename = await target
    const flags = write ? constants.O_RDWR | constants.O_CREAT : constants.O_RDONLY
    const handle = await open(filename, flags | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
      const stat = await handle.stat()
      if (!stat.isFile() || (write && stat.nlink > 1)) throw new Error('Unsafe torrent file')
      return handle
    } catch (error) {
      await handle.close()
      throw error
    }
  }

  async #transfer(file: Entry, start: number, data: Uint8Array, write: boolean): Promise<void> {
    let key: string
    let entry: Handle | undefined
    while (true) {
      key = write || this.#handles.has('w:' + file.path) ? 'w:' + file.path : 'r:' + file.path
      entry = this.#handles.get(key)
      if (entry) break
      let previous: Handle | undefined
      if (this.#handles.size >= MAX_HANDLES) {
        for (const [id, candidate] of this.#handles) {
          if (candidate.users) continue
          previous = candidate
          this.#handles.delete(id)
          break
        }
        if (!previous) {
          await new Promise<void>((resolve) => this.#waiting.push(resolve))
          continue
        }
      }
      entry = { file: this.#open(file, write, previous), users: 0 }
      break
    }
    this.#handles.delete(key)
    this.#handles.set(key, entry)
    entry.users++
    try {
      const handle = await entry.file.catch((err: unknown) => {
        if (this.#handles.get(key) === entry) this.#handles.delete(key)
        throw err
      })
      let done = 0
      while (done < data.length) {
        const pos = start - file.offset + done
        const n = write
          ? (await handle.write(data, done, data.length - done, pos)).bytesWritten
          : (await handle.read(data, done, data.length - done, pos)).bytesRead
        if (!n) throw new Error(write ? 'Short file write' : 'Missing torrent data')
        done += n
      }
    } finally {
      if (--entry.users === 0) this.#waiting.shift()?.()
    }
  }

  #firstFile(start: number): number {
    let low = 0
    let high = this.#files.length
    while (low < high) {
      const mid = Math.floor((low + high) / 2)
      const file = this.#files[mid]!
      if (file.offset + file.length <= start) low = mid + 1
      else high = mid
    }
    return low
  }

  async canReuse(index: number): Promise<boolean> {
    const start = index * this.chunkLength
    const end = start + this.chunkLength
    for (let i = this.#firstFile(start); i < this.#files.length; i++) {
      const file = this.#files[i]!
      if (file.offset >= end) break
      if (!file.length) continue
      if (file.reusable === undefined) {
        try {
          const stat = await lstat(await this.#target(file.path, false))
          file.reusable = stat.isFile() && stat.size === 0
        } catch (error) {
          file.reusable = missing(error)
        }
      }
      if (!file.reusable) return false
    }
    return true
  }

  async #piece(
    index: number,
    opts: Parameters<ChunkStore['get']>[1],
    input?: Uint8Array
  ): Promise<Uint8Array> {
    if (this.#closed) throw new Error('Storage is closed')
    const base = index * this.chunkLength
    const size = Math.min(this.chunkLength, this.#length - base)
    const offset = opts.offset ?? 0
    const length = opts.length ?? size - offset
    if (
      !Number.isSafeInteger(index) ||
      index < 0 ||
      size <= 0 ||
      !Number.isSafeInteger(offset) ||
      !Number.isSafeInteger(length) ||
      offset < 0 ||
      length < 0 ||
      offset + length > size ||
      (input && input.length !== size)
    ) {
      throw new RangeError('Invalid torrent piece range')
    }
    const data = input ?? new Uint8Array(length)
    const start = base + offset
    const end = start + length
    const low = this.#firstFile(start)
    const first = this.#files[low]
    if (first && first.offset <= start && first.offset + first.length >= end) {
      await this.#transfer(first, start, data, !!input)
      return data
    }

    // Gaps in v2 and hybrid torrents have no backing file. Validate before writing.
    let cursor = start
    let limit = low
    while (limit < this.#files.length && this.#files[limit]!.offset < end) {
      const file = this.#files[limit++]!
      if (
        input &&
        cursor < file.offset &&
        data.subarray(cursor - start, file.offset - start).some(Boolean)
      )
        throw new Error('Invalid padding')
      cursor = file.offset + file.length
    }
    if (input && cursor < end && data.subarray(cursor - start).some(Boolean))
      throw new Error('Invalid padding')

    // Drain every started transfer, even on failure, before close can release the handles.
    for (let i = low; i < limit; i += MAX_HANDLES) {
      const batch: Promise<void>[] = []
      for (let j = i; j < Math.min(i + MAX_HANDLES, limit); j++) {
        const file = this.#files[j]!
        if (!file.length) continue
        const from = Math.max(start, file.offset)
        const to = Math.min(end, file.offset + file.length)
        batch.push(this.#transfer(file, from, data.subarray(from - start, to - start), !!input))
      }
      for (const result of await Promise.allSettled(batch)) {
        if (result.status === 'rejected') throw result.reason
      }
    }
    return data
  }

  get(index: number, opts: Parameters<ChunkStore['get']>[1], cb: Read): void {
    const task = this.#piece(index, opts)
    this.#pending.add(task)
    void task.finally(() => this.#pending.delete(task)).then((data) => cb(null, data), cb)
  }

  put(index: number, data: Uint8Array, cb: Done): void {
    const task = this.#piece(index, {}, data)
    this.#pending.add(task)
    void task.finally(() => this.#pending.delete(task)).then(() => cb(), cb)
  }

  async #finish(remove: boolean): Promise<void> {
    if (this.#closed) throw new Error('Storage is closed')
    this.#closed = true
    await Promise.allSettled(this.#pending)
    const handles = [...this.#handles.values()]
    this.#handles.clear()
    await Promise.all(handles.map(async ({ file }) => (await file).close()))
    if (!remove) return
    const dirs = new Set<string>()
    for (const file of this.#files) {
      try {
        const filename = await this.#target(file.path, false)
        if (!(await lstat(filename)).isFile()) throw new Error('Unsafe torrent file')
        await unlink(filename)
        if (this.#uid) {
          for (let dir = path.dirname(filename); dir !== this.#root; dir = path.dirname(dir))
            dirs.add(dir)
        }
      } catch (error) {
        if (!missing(error)) throw error
      }
    }
    for (const dir of [...dirs].sort((a, b) => b.length - a.length)) {
      try {
        await rmdir(dir)
      } catch (error) {
        if (!['ENOENT', 'ENOTEMPTY', 'EEXIST'].includes((error as NodeJS.ErrnoException).code!))
          throw error
      }
    }
  }

  close(cb: Done): void {
    void this.#finish(false).then(() => cb(), cb)
  }

  destroy(cb: Done): void {
    void this.#finish(true).then(() => cb(), cb)
  }
}
