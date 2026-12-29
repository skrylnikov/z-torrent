import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import bencode from 'bencode'
import { expect, onTestFinished, test } from 'vitest'

import { parseTorrentSync, toTorrentFile } from '@z-torrent/core/parse'
import { MemoryChunkStore } from '@z-torrent/core/utils'

import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS, waitForEvent } from '../common.js'
import { createTorrentPromise } from '../create/helpers.js'

const pieceLength = 16384
const opts = { announce: [], pieceLength, store: MemoryChunkStore }
function localClient(): ZTorrent {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, tcpHost: '127.0.0.1', utp: false })
  onTestFinished(() => new Promise<void>((resolve) => client.destroy(resolve)))
  return client
}

test('BEP 38 merges bounded hints without changing the info dictionary', async () => {
  const inner = Buffer.alloc(20, 1)
  const outer = 'ab'.repeat(20)
  const raw = await createTorrentPromise(Buffer.from('data'), {
    ...opts,
    name: 'a',
    info: { similar: [inner], collections: ['inner'] },
    similar: [outer.toUpperCase(), outer],
    collections: ['outer', 'inner'],
  })
  const parsed = parseTorrentSync(raw)
  expect(parsed.similar).toEqual([inner.toString('hex'), outer])
  expect(parsed.collections).toEqual(['inner', 'outer'])
  const copy = parseTorrentSync(toTorrentFile(parsed))
  expect(copy.infoHash).toBe(parsed.infoHash)
  expect(copy.similar).toEqual(parsed.similar)
  expect(copy.collections).toEqual(parsed.collections)
  const malformed = bencode.encode({
    info: parsed.info,
    similar: [Buffer.alloc(32), 123],
    collections: [
      '',
      Buffer.from([255]),
      'x'.repeat(257),
      ...Array.from({ length: 300 }, (_, i) => String(i)),
    ],
  })
  const limited = parseTorrentSync(malformed)
  expect(limited.similar).toEqual([inner.toString('hex')])
  expect(limited.collections).toHaveLength(255)
  expect(limited.collections!.slice(0, 2)).toEqual(['inner', '0'])
  await expect(
    createTorrentPromise(Buffer.from('a'), { ...opts, similar: ['bad'] })
  ).rejects.toThrow('BEP 38')
})

test('BEP 38 reuses renamed, reordered pieces via a reverse hint without network traffic', async () => {
  const client = localClient()
  const a = Buffer.alloc(pieceLength, 1)
  const b = Buffer.alloc(pieceLength, 2)
  const raw = await createTorrentPromise(Buffer.concat([b, a]), { ...opts, name: 'next' })
  const seed = client.seed(Buffer.concat([a, b]), {
    ...opts,
    name: 'old',
    similar: [parseTorrentSync(raw).infoHash!],
  })
  await waitForEvent(seed, 'seed')
  const target = client.add(raw, { store: MemoryChunkStore })
  await waitForEvent(target, 'ready')
  expect(target.done).toBe(true)
  expect(target.received).toBe(0)
  expect(target.reusedBytes).toBe(2 * pieceLength)
  expect(Buffer.from(await target.files[0]!.arrayBuffer()).equals(Buffer.concat([b, a]))).toBe(true)
})

test('BEP 38 rechecks same-name data across piece sizes and skips changed bytes', async () => {
  const client = localClient()
  const data = Buffer.alloc(pieceLength * 4, 3)
  const common = { ...opts, name: 'episode', collections: ['season'] }
  const seed = client.seed(Buffer.from(data), common)
  await waitForEvent(seed, 'seed')
  data[data.length - 1] = 4
  const raw = await createTorrentPromise(data, { ...common, pieceLength: pieceLength * 2 })
  const target = client.add(raw, { store: MemoryChunkStore })
  await waitForEvent(target, 'ready')
  expect(target.reusedBytes).toBe(pieceLength * 2)
  expect(target.bitfield!.get(0)).toBe(true)
  expect(target.bitfield!.get(1)).toBe(false)
  expect(target.done).toBe(false)
})

test('BEP 38 excludes private, unrelated and deselected torrents', async () => {
  const client = localClient()
  const data = Buffer.from('public')
  const seed = client.seed(Buffer.from(data), { ...opts, name: 'old' })
  await waitForEvent(seed, 'seed')
  const secret = client.seed(Buffer.from(data), { ...opts, name: 'secret', private: true })
  await waitForEvent(secret, 'seed')
  for (const [name, similar] of [
    ['unrelated', []],
    ['private', [seed.infoHash]],
    ['hidden', [secret.infoHash]],
    ['skip', [seed.infoHash]],
  ] as const) {
    const raw = await createTorrentPromise(Buffer.from(data), {
      ...opts,
      name,
      similar,
      private: name === 'private',
    })
    const target = client.add(raw, { store: MemoryChunkStore, deselect: name === 'skip' })
    await waitForEvent(target, 'ready')
    expect(target.reusedBytes).toBe(0)
    expect(target.done).toBe(false)
  }
})

test('BEP 38 copies missing disk files without overwriting existing bytes', async () => {
  const path = await mkdtemp(join(tmpdir(), 'zt-reuse-'))
  onTestFinished(() => rm(path, { recursive: true, force: true }))
  const client = localClient()
  const data = Buffer.alloc(pieceLength * 2 + 1, 7)
  const seed = client.seed(Buffer.from(data), { ...opts, name: 'source' })
  await waitForEvent(seed, 'seed')
  await writeFile(join(path, 'occupied'), 'original')
  for (const name of ['copy', 'occupied']) {
    const raw = await createTorrentPromise(Buffer.from(data), {
      ...opts,
      name,
      similar: [seed.infoHash],
    })
    const target = client.add(raw, { path })
    await waitForEvent(target, 'ready')
    const bytes = await readFile(join(path, name))
    if (name === 'copy') {
      expect(target.reusedBytes).toBe(data.length)
      expect(bytes.equals(data)).toBe(true)
    } else {
      expect(bytes.toString()).toBe('original')
      expect(target.reusedBytes).toBe(0)
      expect(target.bitfield!.get(0)).toBe(false)
    }
  }
})

test('BEP 38 verifies hybrid pieces against both hashes and counts only file bytes', async () => {
  const client = localClient()
  const files = (): Buffer[] =>
    ['a', 'b'].map((name) => Object.assign(Buffer.from(name.repeat(37)), { name }))
  const seed = client.seed(files(), { ...opts, name: 'v2-source', protocolVersion: 'v2' })
  await waitForEvent(seed, 'seed')
  const raw = await createTorrentPromise(files(), {
    ...opts,
    name: 'hybrid-copy',
    protocolVersion: 'hybrid',
    similar: [seed.infoHash],
  })
  const copy = client.add(raw, { store: MemoryChunkStore })
  await waitForEvent(copy, 'ready')
  expect(copy.done).toBe(true)
  expect(copy.reusedBytes).toBe(74)
  const meta = parseTorrentSync(raw)
  meta.info!.pieces![0] = meta.info!.pieces![0]! ^ 1
  const corrupt = client.add(toTorrentFile(meta), { store: MemoryChunkStore })
  await waitForEvent(corrupt, 'ready')
  expect(corrupt.bitfield!.get(0)).toBe(false)
  expect(corrupt.reusedBytes).toBe(37)
})
