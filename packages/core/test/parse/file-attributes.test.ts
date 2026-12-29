import bencode from 'bencode'
import { expect, test } from 'vitest'

import { parseTorrentSync, toTorrentFile } from '@z-torrent/core/parse'

const base = { name: 'bundle', 'piece length': 16384, pieces: Buffer.alloc(20) }
const sha1 = Buffer.alloc(20, 42)
const file = { path: ['dir', 'target'], length: 3, attr: 'zxh', sha1 }
const link = { path: ['alias'], attr: 'l', 'symlink path': file.path }
const attributes = { hidden: true, executable: true, sha1: sha1.toString('hex'), symlink: null }

test('BEP 47 preserves single-file hints and ignores unknown flags', () => {
  const torrent = parseTorrentSync(
    bencode.encode({ info: { ...base, length: 3, attr: 'xhz', sha1 } })
  )
  expect(torrent.files![0]!.attributes).toEqual(attributes)
  expect(parseTorrentSync(toTorrentFile(torrent)).infoHash).toBe(torrent.infoHash)
})

test('BEP 47 handles omitted padding paths and symlink lengths without changing info', () => {
  const info = { ...base, files: [file, { attr: 'p', length: 16381 }, link] }
  const torrent = parseTorrentSync(bencode.encode({ info }))
  expect(torrent.files![0]!.attributes).toEqual(attributes)
  expect(torrent.files![2]).toMatchObject({
    length: 0,
    offset: 16384,
    attributes: { symlink: 'dir/target' },
  })
  expect(torrent.infoBuffer).toEqual(bencode.encode(info))
  expect(parseTorrentSync(toTorrentFile(torrent)).infoHash).toBe(torrent.infoHash)
})

test('BEP 47 rejects broken attributes and unsafe or indirect symlink targets', () => {
  for (const entry of [
    { ...file, sha1: Buffer.alloc(19) },
    { ...link, length: 1 },
    { ...link, attr: 'lp' },
    ...[[], ['..', 'target'], ['dir/target'], ['missing'], ['alias']].map((target) => ({
      ...link,
      'symlink path': target,
    })),
  ]) {
    expect(() =>
      parseTorrentSync(bencode.encode({ info: { ...base, files: [file, entry] } }))
    ).toThrow(/symlink|sha1/i)
  }
})

test('BEP 47 retains attributes on v2 file tree leaves', () => {
  const info = {
    name: 'bundle',
    'piece length': 16384,
    'meta version': 2,
    'file tree': {
      alias: { '': { attr: 'l', 'symlink path': file.path } },
      dir: { target: { '': { length: 3, attr: 'hx', sha1, 'pieces root': Buffer.alloc(32, 1) } } },
    },
  }
  const torrent = parseTorrentSync(bencode.encode({ info, 'piece layers': {} }))
  expect(torrent.files![0]).toMatchObject({ length: 0, attributes: { symlink: 'dir/target' } })
  expect(torrent.files![1]!.attributes).toEqual(attributes)
})

test('hybrid files combine flags and require matching link targets', () => {
  const info = {
    ...base,
    'meta version': 2,
    files: [{ ...file, attr: 'h' }],
    'file tree': {
      dir: { target: { '': { length: 3, attr: 'x', 'pieces root': Buffer.alloc(32, 1) } } },
    },
  }
  const bytes = (): Uint8Array => bencode.encode({ info, 'piece layers': {} })
  expect(parseTorrentSync(bytes()).files![0]!.attributes).toEqual(attributes)
  Object.assign(info.files[0]!, link)
  expect(() => parseTorrentSync(bytes())).toThrow(/symlink/)
})
