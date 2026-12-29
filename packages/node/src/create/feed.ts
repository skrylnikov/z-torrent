import { constants } from 'node:fs'
import { lstat, open, stat } from 'node:fs/promises'
import path from 'node:path'

import { sha1 } from '@noble/hashes/sha1'

import type { FileItem } from './index.js'

export interface FeedOptions {
  /** Root-level filenames in publication order. */
  items: string[]
  archive?: boolean
  archive_next?: string
  prev?: string
  source?: string
}

export async function feedFiles(
  root: string,
  feed: FeedOptions,
  keyPath?: string
): Promise<FileItem[]> {
  if (!Array.isArray(feed.items) || !feed.items.length || !(await lstat(root)).isDirectory())
    throw new Error('Expected nonempty feed directory')
  const key = keyPath ? await stat(keyPath) : undefined
  const files: FileItem[] = []
  const seen = new Set<string>()
  for (const name of feed.items) {
    if (
      typeof name !== 'string' ||
      !name ||
      name === '.' ||
      name === '..' ||
      /[\\/:\0]/.test(name) ||
      seen.has(name)
    )
      throw new Error('Invalid or duplicate feed filename')
    seen.add(name)
    const filename = path.join(root, name)
    const item = await lstat(filename)
    if (!item.isFile() || item.size > 64 << 20)
      throw new Error('Expected regular feed file up to 64 MiB')
    if (key && item.dev === key.dev && item.ino === key.ino)
      throw new Error('Signing key must be outside the torrent payload')
    async function* read(): AsyncGenerator<Uint8Array> {
      const handle = await open(
        filename,
        constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK
      )
      try {
        const current = await handle.stat()
        if (current.dev !== item.dev || current.ino !== item.ino || current.size !== item.size)
          throw new Error('Feed file changed')
        const digest = sha1.create()
        let size = 0
        for await (const chunk of handle.createReadStream({
          autoClose: false,
        }) as AsyncIterable<Uint8Array>) {
          size += chunk.length
          if (size > item.size) throw new Error('Feed file changed')
          digest.update(chunk)
          yield chunk
        }
        if (size !== item.size) throw new Error('Feed file changed')
        file.sha1 = digest.digest()
      } finally {
        await handle.close()
      }
    }
    const file: FileItem = { path: [name], length: item.size, getStream: read() }
    files.push(file)
  }
  return files
}

export function padFeed(files: FileItem[], pieceLength: number): FileItem[] {
  return files.flatMap((file) => {
    const length = (pieceLength - (file.length % pieceLength)) % pieceLength
    if (!length) return [file]
    function* zeros(): Generator<Uint8Array> {
      yield new Uint8Array(length)
    }
    return [file, { length, path: ['.pad', String(length)], attr: 'p', getStream: zeros() }]
  })
}
