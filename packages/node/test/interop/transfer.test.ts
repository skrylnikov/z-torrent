import { execFile, spawn } from 'node:child_process'
import { once } from 'node:events'
import { existsSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { promisify } from 'node:util'

import bencode from 'bencode'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { describe, expect, onTestFinished, test } from 'vitest'
import WebTorrent, { type Torrent as WebTorrentInstance, type TorrentOptions } from 'webtorrent'

import { createTorrent } from '@z-torrent/node/create'
import { fixtures } from '@z-torrent/fixtures'

import { ZTorrent, type Torrent } from '../../dist/index.js'
import { waitForEvent, LOCAL_CLIENT_OPTIONS } from '../common.js'

const options = { ...LOCAL_CLIENT_OPTIONS, utp: false, utPex: false, webSeeds: false }
const payload = fixtures.leaves.content!
// WebTorrent calls new this._store, but its declarations require a callable factory.
const store = MemoryChunkStore as typeof MemoryChunkStore & NonNullable<TorrentOptions['store']>
const FIXTURE_HASH = 'd2474e86c95b19b8bcfdb92bc12c9d44667cfa36'
const FIXTURE_OPTIONS = {
  name: 'Leaves of Grass by Walt Whitman.epub',
  pieceLength: 16384,
  announce: [],
}

test('µTorrent 3.3 fixture matches the entire generated v1 info dictionary', async () => {
  const generated = await new Promise<Uint8Array>((resolve, reject) => {
    createTorrent(Buffer.from(payload), { ...FIXTURE_OPTIONS }, (err, data) => {
      if (err) reject(err)
      else resolve(data!)
    })
  })
  const reference = bencode.decode(fixtures.leaves.torrent!) as {
    'created by': Uint8Array
    info: unknown
  }
  expect(Buffer.from(reference['created by']).toString()).toBe('uTorrent/3300')
  expect((bencode.decode(Buffer.from(generated)) as { info: unknown }).info).toEqual(reference.info)
})

function torrentInfo(torrent: Torrent | WebTorrentInstance): object {
  if (!('info' in torrent) || !torrent.info || typeof torrent.info !== 'object')
    throw new Error('Missing torrent info')
  return torrent.info
}
type TransferClient = {
  readonly torrentPort: number
  add(id: string | Uint8Array, opts: { store: typeof store }): Torrent | WebTorrentInstance
  seed(
    data: Buffer | Buffer[],
    opts: {
      store: typeof store
      name: string
      pieceLength?: number
      announce?: string[]
      info?: { source: string }
    }
  ): Torrent | WebTorrentInstance
}

function client(kind: 'Z-Torrent', secure?: boolean): ZTorrent
function client(kind: 'Z-Torrent' | 'WebTorrent', secure?: boolean): TransferClient
function client(kind: 'Z-Torrent' | 'WebTorrent', secure = false): TransferClient {
  const instance =
    kind === 'Z-Torrent'
      ? new ZTorrent({ ...options, secure })
      : new WebTorrent({ ...options, secure: 0 })
  onTestFinished(async () => {
    if (!instance.destroyed) await new Promise<void>((resolve) => instance.destroy(() => resolve()))
  })
  return instance
}

function download(receiver: ZTorrent, id: string | Uint8Array, port: number): Promise<Torrent>
function download(
  receiver: TransferClient,
  id: string | Uint8Array,
  port: number
): Promise<Torrent | WebTorrentInstance>
async function download(
  receiver: TransferClient,
  id: string | Uint8Array,
  port: number
): Promise<Torrent | WebTorrentInstance> {
  const torrent = receiver.add(id, { store })
  await waitForEvent(torrent, 'infoHash')
  const done = waitForEvent(torrent, 'done')
  expect(torrent.addPeer(`127.0.0.1:${port}`)).toBe(true)
  await done
  expect(torrent.downloaded).toBeGreaterThan(0)
  return torrent
}

for (const sender of ['Z-Torrent', 'WebTorrent'] as const) {
  const receiver = sender === 'Z-Torrent' ? 'WebTorrent' : 'Z-Torrent'
  describe(`${sender} → ${receiver}`, () => {
    test('magnet acquires metadata and transfers the µTorrent fixture', async () => {
      const source = client(sender)
      const seed = source.seed(Buffer.from(payload), { store, ...FIXTURE_OPTIONS })
      await waitForEvent(seed, 'seed')
      expect(seed.infoHash).toBe(FIXTURE_HASH)
      const result = await download(
        client(receiver),
        `magnet:?xt=urn:btih:${seed.infoHash}`,
        source.torrentPort
      )
      expect(result.files).toHaveLength(1)
      expect(Buffer.from(await result.files[0]!.arrayBuffer()).equals(payload)).toBe(true)
    })

    test('magnet reassembles metadata spanning multiple BEP 9 messages', async () => {
      const source = client(sender)
      const seed = source.seed(Buffer.from(payload), {
        store,
        ...FIXTURE_OPTIONS,
        info: { source: 'x'.repeat(32768) },
      })
      await waitForEvent(seed, 'seed')
      expect(bencode.encode(torrentInfo(seed)).length).toBeGreaterThan(32768)
      const result = await download(
        client(receiver),
        `magnet:?xt=urn:btih:${seed.infoHash}`,
        source.torrentPort
      )
      expect(torrentInfo(result)).toEqual(torrentInfo(seed))
      expect(Buffer.from(await result.files[0]!.arrayBuffer()).equals(payload)).toBe(true)
    })

    test('multi-file torrent with a shared piece and short final block', async () => {
      const source = client(sender)
      const inputs = [
        Object.assign(Buffer.from(payload.subarray(0, 17001)), { name: 'a.txt' }),
        Object.assign(Buffer.from(payload.subarray(17001, 70003)), { name: 'sub/б.bin' }),
      ]
      const seed = source.seed(inputs, { store, name: 'bundle', pieceLength: 32768, announce: [] })
      await waitForEvent(seed, 'seed')
      const result = await download(client(receiver), seed.torrentFile!, source.torrentPort)
      expect(result.files.map((file) => file.path)).toEqual(['bundle/a.txt', 'bundle/sub/б.bin'])
      for (const [index, file] of result.files.entries()) {
        expect(Buffer.from(await file.arrayBuffer()).equals(inputs[index]!)).toBe(true)
      }
    })
  })
}

const localPython = join(import.meta.dirname, '../../../../node_modules/.interop-venv/bin/python')
const python = process.env['INTEROP_PYTHON'] || (existsSync(localPython) ? localPython : 'python3')
const helper = join(import.meta.dirname, 'reference.py')

async function scratchDirectory(): Promise<string> {
  const dir = await mkdtemp(join(tmpdir(), 'z-torrent-interop-'))
  onTestFinished(() => rm(dir, { recursive: true, force: true }))
  return dir
}

const scenarios = [
  ['v1', 'magnet'],
  ['hybrid', 'torrent'],
  ['v2', 'torrent'],
  ['v2', 'magnet'],
  ['hybrid', 'magnet'],
  ['hybrid', 'dual'],
  ['v1', 'encrypted'],
  ['v2', 'multi'],
  ['hybrid', 'multi'],
  ['v2', 'large'],
] as const

function magnetId(version: string, mode: string, hash: string, v2: string): string | null {
  if (version === 'v1') return `magnet:?xt=urn:btih:${hash}`
  if (mode === 'dual') return `magnet:?xt=urn:btih:${hash}&xt=urn:btmh:1220${v2}`
  if (mode === 'magnet' || mode === 'large') return `magnet:?xt=urn:btmh:1220${v2}`
  return null
}

function singleFile(mode: string): Buffer {
  // 513 pieces cross the BEP 52 limit of 512 hashes per request.
  return mode === 'large' ? Buffer.alloc(512 * 32768 + 7, payload) : Buffer.from(payload)
}

describe.runIf(process.env['Z_TORRENT_INTEROP'] === '1')('libtorrent', () => {
  test.each(scenarios)('Z-Torrent downloads %s %s from libtorrent', async (version, mode) => {
    const dir = await scratchDirectory()
    if (mode === 'multi') {
      await mkdir(join(dir, 'bundle'))
      await writeFile(join(dir, 'bundle/a.bin'), payload.subarray(0, 17001))
      await writeFile(join(dir, 'bundle/b.bin'), payload.subarray(17001))
    } else await writeFile(join(dir, 'payload.bin'), singleFile(mode))
    const peer = spawn(python, [helper, 'seed', dir, version, mode], {
      stdio: ['pipe', 'pipe', 'inherit'],
      timeout: 35000,
    })
    const exit: Promise<unknown[]> = once(peer, 'close')
    onTestFinished(async () => {
      peer.stdin.end()
      const [code] = await exit
      expect(code).toBe(0)
    })
    const lines = createInterface({ input: peer.stdout })
    const firstLine: Promise<unknown[]> = once(lines, 'line')
    const [line] = await Promise.race([
      firstLine,
      exit.then(() => {
        throw new Error('libtorrent exited before it was ready')
      }),
    ])
    if (typeof line !== 'string') throw new Error('Missing interop handshake')
    const { port, hash, v2 } = JSON.parse(line) as { port: number; hash: string; v2: string }
    const id = magnetId(version, mode, hash, v2) ?? (await readFile(join(dir, 'seed.torrent')))
    const result = await download(client('Z-Torrent', mode === 'encrypted'), id, port)
    expect(result.version).toBe(version)
    if (version === 'v2') expect(result.magnetURI).not.toContain('urn:btih:')
    if (version !== 'v1') expect(result.infoHashV2).toBe(v2)
    expect(result.infoHash).toBe(hash.slice(0, 40))
    if (mode === 'multi') {
      const a = result.files.find((f) => f.path === 'bundle/a.bin')!
      const b = result.files.find((f) => f.path === 'bundle/b.bin')!
      expect(b.offset).toBe(32768)
      expect(Buffer.from(await a.arrayBuffer()).equals(payload.subarray(0, 17001))).toBe(true)
      expect(Buffer.from(await b.arrayBuffer()).equals(payload.subarray(17001))).toBe(true)
      expect(result.progress).toBe(1)
      return
    }
    expect(result.files).toHaveLength(1)
    expect(result.files[0]!.path).toBe('payload.bin')
    expect(Buffer.from(await result.files[0]!.arrayBuffer()).equals(singleFile(mode))).toBe(true)
  })

  test.each(scenarios)(
    'libtorrent downloads %s %s from Z-Torrent',
    async (protocolVersion, mode) => {
      const dir = await scratchDirectory()
      const source = client('Z-Torrent', mode === 'encrypted')
      const data =
        mode === 'multi'
          ? [
              Object.assign(Buffer.from(payload.subarray(17001)), { name: 'b.bin' }),
              Object.assign(Buffer.from(payload.subarray(0, 17001)), { name: 'a.bin' }),
            ]
          : singleFile(mode)
      const seed = source.seed(data, {
        store,
        name: mode === 'multi' ? 'bundle' : 'payload.bin',
        pieceLength: 32768,
        announce: [],
        protocolVersion,
      })
      await waitForEvent(seed, 'seed')
      const magnet = magnetId(protocolVersion, mode, seed.infoHash, seed.infoHashV2)
      if (!magnet) await writeFile(join(dir, 'seed.torrent'), seed.torrentFile!)
      await promisify(execFile)(
        python,
        [helper, 'download', dir, magnet ?? 'torrent', String(source.torrentPort), mode],
        { timeout: 25000 }
      )
      if (mode === 'multi') {
        expect((await readFile(join(dir, 'bundle/a.bin'))).equals(payload.subarray(0, 17001))).toBe(
          true
        )
        expect((await readFile(join(dir, 'bundle/b.bin'))).equals(payload.subarray(17001))).toBe(
          true
        )
      } else expect((await readFile(join(dir, 'payload.bin'))).equals(singleFile(mode))).toBe(true)
    }
  )
})
