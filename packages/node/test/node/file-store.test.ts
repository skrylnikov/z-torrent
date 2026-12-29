import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, readFile, readdir, rename, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'

import bencode from 'bencode'
import { expect, onTestFinished, test } from 'vitest'

import type Wire from '@z-torrent/core/protocol'
import { MemoryChunkStore } from '@z-torrent/core/utils'

import { createTorrent } from '../../dist/create.js'
import { ZTorrent } from '../../dist/index.js'
import FileStore from '../../src/lib/file-store.js'
import { LOCAL_CLIENT_OPTIONS, waitForEvent } from '../common.js'

async function tempDir(): Promise<string> {
  const dir = await mkdtemp(join(tmpdir(), 'zt-store-'))
  onTestFinished(() => rm(dir, { recursive: true, force: true }))
  return dir
}

test('reads existing files across boundaries and preserves bytes outside a write', async () => {
  const path = await tempDir()
  await writeFile(join(path, 'a'), 'abc')
  await writeFile(join(path, 'b'), 'def')
  const store = new FileStore(4, {
    path,
    length: 6,
    files: [
      { path: 'a?', offset: 0, length: 3 },
      { path: 'b', offset: 3, length: 3 },
    ],
  })
  const get = promisify(store.get.bind(store))
  const put = promisify(store.put.bind(store))
  try {
    expect(await get(0, { offset: 2, length: 2 })).toEqual(new Uint8Array([99, 100]))
    await put(1, Buffer.from('XY'))
    expect(await readFile(join(path, 'b'), 'utf8')).toBe('dXY')
    await expect(get(1, { length: 3 })).rejects.toThrow(RangeError)
    await expect(put(1, Buffer.from('X'))).rejects.toThrow(RangeError)
  } finally {
    await promisify(store.close.bind(store))()
  }
  await expect(get(0, {})).rejects.toThrow('closed')
})

test('close drains concurrent writes beyond the handle limit and destroy keeps unrelated files', async () => {
  const path = await tempDir()
  const files = Array.from({ length: 96 }, (_, offset) => ({
    path: String(offset),
    offset,
    length: 1,
  }))
  const opts = { path, files, length: files.length, addUID: true, name: 'bundle' }
  const store = new FileStore(1, opts)
  const put = promisify(store.put.bind(store))
  await Promise.all([
    ...files.map(({ offset }) => put(offset, Uint8Array.of(offset))),
    promisify(store.close.bind(store))(),
  ])
  const next = new FileStore(1, opts)
  const get = promisify(next.get.bind(next))
  try {
    const bytes = await Promise.all(files.map(({ offset }) => get(offset, {})))
    expect(bytes).toEqual(files.map(({ offset }) => Uint8Array.of(offset)))
    await writeFile(join(path, 'bundle', 'other'), 'keep')
  } finally {
    await promisify(next.destroy.bind(next))()
  }
  expect(await readdir(join(path, 'bundle'))).toEqual(['other'])
})

test('one piece spans multiple batches of files and validates padding before writing', async () => {
  const path = await tempDir()
  const data = Uint8Array.from({ length: 130 }, (_, i) => (i % 2 ? 0 : i + 1))
  const files = Array.from({ length: 65 }, (_, i) => ({
    path: 'bundle/' + i,
    offset: 2 * i,
    length: 1,
  }))
  const store = new FileStore(data.length, { path, files, length: data.length })
  const put = promisify(store.put.bind(store))
  const get = promisify(store.get.bind(store))
  try {
    const invalid = data.slice()
    invalid[129] = 1
    await expect(put(0, invalid)).rejects.toThrow('Invalid padding')
    expect(await readdir(path)).toEqual([])
    await put(0, data)
    expect(await get(0, { offset: 1, length: 128 })).toEqual(data.slice(1, 129))
    expect(await get(0, {})).toEqual(data)
  } finally {
    await promisify(store.close.bind(store))()
  }
})

test('a later open rechecks a directory replaced by a link', async () => {
  const path = await tempDir()
  const outside = await tempDir()
  const store = new FileStore(1, {
    path,
    length: 2,
    files: [
      { path: 'dir/a', offset: 0, length: 1 },
      { path: 'dir/b', offset: 1, length: 1 },
    ],
  })
  const put = promisify(store.put.bind(store))
  try {
    await put(0, Uint8Array.of(1))
    await rename(join(path, 'dir'), join(path, 'old'))
    await symlink(outside, join(path, 'dir'), 'junction')
    await expect(put(1, Uint8Array.of(2))).rejects.toThrow('Unsafe')
    expect(await readdir(outside)).toEqual([])
  } finally {
    await promisify(store.close.bind(store))()
  }
})

test('rejects traversal and refuses writes and deletion through a directory link', async () => {
  const path = await tempDir()
  const outside = await tempDir()
  const make = (name: string): FileStore =>
    new FileStore(1, { path, length: 1, files: [{ path: name, offset: 0, length: 1 }] })
  expect(() => make('../file')).toThrow()
  await symlink(outside, join(path, 'link'), 'junction')
  await writeFile(join(outside, 'file'), 'x')
  const store = make('link/file')
  await expect(promisify(store.put.bind(store))(0, Uint8Array.of(1))).rejects.toThrow('Unsafe')
  await expect(promisify(store.destroy.bind(store))()).rejects.toThrow('Unsafe')
  expect(await readFile(join(outside, 'file'), 'utf8')).toBe('x')
})

test.skipIf(process.platform === 'win32')(
  'seed reads the original target of a local file link',
  async () => {
    const path = await tempDir()
    const source = join(path, 'source')
    const link = join(path, 'link')
    await writeFile(source, 'seed')
    await symlink(source, link)
    const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
    try {
      const torrent = client.seed(link, { announce: [] })
      await new Promise<void>((resolve, reject) => {
        torrent.once('error', reject)
        torrent.once('seed', resolve)
      })
      await rename(link, join(path, 'old'))
      expect(torrent.files[0]!.name).toBe('link')
      expect(Buffer.from(await torrent.files[0]!.arrayBuffer()).toString()).toBe('seed')
    } finally {
      await promisify(client.destroy.bind(client))()
    }
  }
)

test('empty files never truncate existing data or follow directory links', async () => {
  const path = await tempDir()
  const outside = await tempDir()
  await writeFile(join(path, 'existing'), 'keep')
  await symlink(outside, join(path, 'link'), 'junction')
  const store = new FileStore(4, {
    path,
    length: 0,
    files: ['existing', 'link/empty'].map((name) => ({ path: name, offset: 0, length: 0 })),
  })
  try {
    await expect(store.prepareEmptyFiles()).rejects.toThrow('Unsafe')
    expect(await readFile(join(path, 'existing'), 'utf8')).toBe('keep')
    expect(await readdir(outside)).toEqual([])
  } finally {
    await promisify(store.close.bind(store))()
  }
})

test.each(['v1', 'v2', 'hybrid'] as const)(
  '%s resumes from disk without padding files',
  async (protocolVersion) => {
    const source = join(await tempDir(), 'bundle')
    await mkdir(source)
    const data = [Buffer.from('first'), Buffer.from('second'), Buffer.alloc(0)]
    await Promise.all(data.map((buf, i) => writeFile(join(source, String(i)), buf)))
    const meta = await new Promise<Uint8Array>((resolve, reject) => {
      createTorrent(source, { announce: [], protocolVersion, pieceLength: 16384 }, (err, bytes) => {
        if (err || !bytes) reject(err ?? new Error('missing metainfo'))
        else resolve(bytes)
      })
    })
    const path = await tempDir()
    for (const resume of [false, true]) {
      const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
      try {
        const torrent = client.add(meta, { path })
        await new Promise<void>((resolve, reject) => {
          torrent.once('error', reject)
          torrent.once('ready', resolve)
        })
        if (!resume) await torrent.load(data.map((buf) => [buf]))
        expect(torrent.done).toBe(true)
        expect((await readdir(join(path, 'bundle'))).sort()).toEqual(['0', '1', '2'])
        expect(await readFile(join(path, 'bundle', '2'))).toHaveLength(0)
      } finally {
        await promisify(client.destroy.bind(client))()
      }
    }
  }
)

test('BEP 47 requests payload only, restores zeros and never creates links or padding', async () => {
  const path = await tempDir()
  const first = Buffer.alloc(16387, 42)
  const second = Buffer.from('second')
  const padded = Buffer.concat([first, Buffer.alloc(32768 - first.length)])
  const pieces = Buffer.concat(
    [padded, second].map((data) => createHash('sha1').update(data).digest())
  )
  const meta = bencode.encode({
    info: {
      name: 'bundle',
      'piece length': 32768,
      pieces,
      files: [
        { length: first.length, path: ['a'], attr: 'hx', sha1: Buffer.alloc(20) },
        { length: padded.length - first.length, attr: 'p' },
        { length: second.length, path: ['b'] },
        { attr: 'l', path: ['alias'], 'symlink path': ['a'] },
      ],
    },
  })
  const opts = { ...LOCAL_CLIENT_OPTIONS, tcpHost: '127.0.0.1', utp: false }
  const owner = new ZTorrent(opts)
  const reader = new ZTorrent(opts)
  onTestFinished(async () => {
    await Promise.all([owner, reader].map((client) => promisify(client.destroy.bind(client))()))
  })
  const seed = owner.add(meta, { store: MemoryChunkStore })
  await waitForEvent(seed, 'ready')
  await seed.load([[first], [second]])
  const requests: number[] = []
  seed.on('wire', (wire: Wire) =>
    wire.on('request', (_index: number, _offset: number, length: number) => {
      requests.push(length)
    })
  )
  const torrent = reader.add(meta, { path })
  await waitForEvent(torrent, 'ready')
  torrent.addPeer('127.0.0.1:' + owner.torrentPort)
  await waitForEvent(torrent, 'done')
  expect(requests.sort((a, b) => a - b)).toEqual([3, 6, 16384])
  expect(torrent.files.map((f) => f.name)).toEqual(['a', 'b', 'alias'])
  expect(torrent.files[0]!.attributes).toMatchObject({
    hidden: true,
    executable: true,
    sha1: '00'.repeat(20),
  })
  expect(torrent.files[2]!.attributes?.symlink).toBe('a')
  expect((await readdir(join(path, 'bundle'))).sort()).toEqual(['a', 'b'])
  expect(await readFile(join(path, 'bundle', 'b'))).toEqual(second)
  const chunk = await new Promise<Uint8Array>((resolve, reject) =>
    torrent.store!.get(0, {}, (err, data) => (err ? reject(err) : resolve(data!)))
  )
  expect(Buffer.from(chunk).equals(padded)).toBe(true)
})
