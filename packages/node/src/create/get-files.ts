import { createReadStream, type ReadStream, type Stats } from 'node:fs'
import { readdir, stat } from 'node:fs/promises'
import path from 'node:path'

const ignoredNames = new Set([
  'npm-debug.log',
  '.DS_Store',
  '.AppleDouble',
  '.LSOverride',
  '.Spotlight-V100',
  'Icon\r',
  '__MACOSX',
  'Thumbs.db',
  'ehthumbs.db',
  'Desktop.ini',
  'desktop.ini',
])

export function isJunk(filename: string): boolean {
  return (
    ignoredNames.has(filename) ||
    filename.startsWith('._') ||
    filename.startsWith('.Spotlight-V100/') ||
    filename.includes('.Trashes') ||
    /^\..*\.swp$/.test(filename) ||
    filename.endsWith('~') ||
    filename.endsWith('@eaDir')
  )
}

export interface FileInfo {
  length: number
  path: string[]
  getStream: () => ReadStream
}

interface CollectedFile {
  length: number
  path: string
}

async function collect(filename: string, key?: Stats): Promise<CollectedFile[]> {
  const stats = await stat(filename)
  if (key && stats.dev === key.dev && stats.ino === key.ino)
    throw new Error('Signing key must be outside the torrent payload')
  if (stats.isFile()) return [{ length: stats.size, path: filename }]
  if (!stats.isDirectory()) throw new Error(`Unsupported file type: ${filename}`)
  const entries = await readdir(filename)
  const files = await Promise.all(
    entries
      .filter((entry) => !entry.startsWith('.') && !isJunk(entry))
      .map((entry) => collect(path.join(filename, entry), key))
  )
  return files.flat()
}

/** Enumerate files in torrent order without opening their streams. */
export async function getFiles(
  root: string,
  keepRoot: boolean,
  keyPath?: string
): Promise<FileInfo[]> {
  const files = await collect(root, keyPath ? await stat(keyPath) : undefined)
  files.sort((a, b) => a.path.localeCompare(b.path))
  const base = keepRoot ? path.dirname(root) : root
  return files.map((file) => ({
    length: file.length,
    path: path.relative(base, file.path).split(path.sep),
    getStream: () => createReadStream(file.path),
  }))
}
