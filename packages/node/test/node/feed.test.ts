import { mkdir, mkdtemp, rm, symlink, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import bencode from 'bencode'
import { expect, onTestFinished, test } from 'vitest'

import { parseTorrentSync, toTorrentFile } from '@z-torrent/core/parse'
import { MemoryChunkStore } from '@z-torrent/core/utils'

import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS, waitForEvent } from '../common.js'
import { createTorrentPromise } from '../create/helpers.js'

const prev = 'magnet:?xt=urn:btih:' + 'ab'.repeat(20)
const source = 'magnet:?xs=urn:btpk:' + 'bc'.repeat(32) + '&s=ff'
const archive_next = 'magnet:?xt=urn:btmh:1220' + 'cd'.repeat(32)

function local(): ZTorrent {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, tcpHost: '127.0.0.1', utp: false })
  onTestFinished(() => new Promise<void>((resolve) => client.destroy(resolve)))
  return client
}

async function folder(): Promise<{ dir: string; item: Uint8Array }> {
  const dir = await mkdtemp(join(tmpdir(), 'zt-feed-'))
  onTestFinished(() => rm(dir, { recursive: true, force: true }))
  const item = await createTorrentPromise(Buffer.from('payload'), {
    name: 'child',
    announce: [],
    collections: ['season'],
  })
  await writeFile(join(dir, 'b.torrent'), item)
  await writeFile(join(dir, 'a.txt'), Buffer.alloc(20, 1))
  await writeFile(join(dir, 'other'), 'unlisted')
  return { dir, item }
}

test('BEP 49 preserves publication order, transfers only the selected item and never queues children', async () => {
  const { dir, item } = await folder()
  const owner = local()
  const head = owner.seed(dir, {
    announce: [],
    feed: { items: ['b.torrent', 'a.txt'], source, prev, archive_next },
  })
  await waitForEvent(head, 'seed')
  expect(head.feed).toEqual({ items: [0, 1], archive: false, source, prev, archive_next })
  expect(head.files.map((f) => f.name)).toEqual(['b.torrent', 'a.txt'])
  expect(head.length).toBe(32768)
  expect(Buffer.from(await head.feedItem(0))).toEqual(Buffer.from(item))
  await expect(head.feedItem(1)).rejects.toThrow(/metainfo/)
  await expect(head.feedItem(2)).rejects.toThrow(/Not a feed item/)
  const reader = local()
  const copy = reader.add(head.torrentFile!, { store: MemoryChunkStore, deselect: true })
  await waitForEvent(copy, 'ready')
  await expect(copy.feedItem(0)).rejects.toThrow(/incomplete/)
  copy.files[0]!.select()
  const done = waitForEvent(copy.files[0]!, 'done')
  copy.addPeer('127.0.0.1:' + owner.torrentPort)
  await done
  expect(copy.files[1]!.done).toBe(false)
  expect(reader.torrents).toHaveLength(1)
  const raw = await copy.feedItem(0)
  expect(Buffer.from(raw)).toEqual(Buffer.from(item))
  const child = reader.add(raw, { store: MemoryChunkStore })
  await waitForEvent(child, 'ready')
  expect(child.collections).toEqual(['season'])
})

test('BEP 49 archives support single items and verify SHA-1 even if pieces are trusted', async () => {
  const { dir, item } = await folder()
  const raw = await createTorrentPromise(dir, {
    announce: [],
    feed: { items: ['b.torrent'], archive: true, archive_next },
  })
  const parsed = parseTorrentSync(raw)
  expect(parsed.feed).toEqual({ items: [0], archive: true, archive_next, prev: null, source: null })
  parsed.info!.files![0]!.sha1!.fill(0)
  const torrent = local().add(toTorrentFile(parsed), { store: MemoryChunkStore })
  await waitForEvent(torrent, 'ready')
  await torrent.load([[item]])
  await expect(torrent.feedItem(0)).rejects.toThrow(/mismatch/)
})

test('BEP 49 skips nested metadata, excludes padding from indices and rejects malformed feeds', () => {
  const info = {
    name: 'feed',
    'piece length': 16384,
    pieces: Buffer.alloc(40),
    bep49: {},
    files: [
      { path: ['meta', 'file'], length: 2 },
      { attr: 'p', length: 16382 },
      { path: ['root'], length: 1, sha1: Buffer.alloc(20) },
    ],
  }
  const parse = (patch: Record<string, unknown>) =>
    parseTorrentSync(bencode.encode({ info: { ...info, ...patch } }))
  expect(parse({}).feed?.items).toEqual([1])
  expect(() => parse({ files: [{ path: ['item'], length: 1 }] })).toThrow(/SHA-1/)
  for (const bep49 of [
    [],
    { archive: 0 },
    { archive: 1, prev },
    { archive: 1, 'bep46 source': source },
    { 'bep46 source': prev },
    { 'bep46 source': source + '&xt=bad' },
    { prev: source },
    { 'archive next': 'https://example.org' },
  ]) {
    expect(() => parse({ bep49 })).toThrow()
  }
})

test('BEP 49 only publishes explicitly named regular root files', async () => {
  const { dir } = await folder()
  await mkdir(join(dir, 'nested'))
  await symlink(join(dir, 'b.torrent'), join(dir, 'link'))
  for (const items of [[], ['../outside'], ['b.torrent', 'b.torrent'], ['nested'], ['link']]) {
    await expect(createTorrentPromise(dir, { feed: { items } })).rejects.toThrow(/feed/i)
  }
})
