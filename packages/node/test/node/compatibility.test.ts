import { EventEmitter, once } from 'node:events'

import bencode from 'bencode'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { expect, onTestFinished, test, vi } from 'vitest'

import { ZTorrentCore, WebConn, type DiscoveryOptions } from '@z-torrent/core'
import { createTorrent } from '@z-torrent/node/create'
import { fixtures } from '@z-torrent/fixtures'

import { ZTorrent } from '../../dist/index.js'
import { waitForEvent, LOCAL_CLIENT_OPTIONS } from '../common.js'

function simulatedClient() {
  const discoveries: Array<{ options: DiscoveryOptions; events: EventEmitter }> = []
  const sockets: (EventEmitter & { destroy: ReturnType<typeof vi.fn> })[] = []
  const client = new ZTorrentCore({
    maxConns: 2,
    dht: false,
    platform: {
      defaultStore: MemoryChunkStore,
      tmpDir: '',
      fsConcurrency: 1,
      utpSupport: false,
      idleCallback: null,
      isBrowser: false,
      createServer: () => {
        throw new Error('unexpected server')
      },
      createDiscovery(options: DiscoveryOptions) {
        const events = Object.assign(new EventEmitter(), { destroy: vi.fn(), complete: vi.fn() })
        discoveries.push({ options, events })
        return events
      },
      connectPeer() {
        const socket = Object.assign(new EventEmitter(), { destroy: vi.fn() })
        sockets.push(socket)
        return socket
      },
    },
  })
  onTestFinished(() => client.destroy())
  return { client, sockets, discoveries }
}

test('enabling PE for one client leaves the next client in plaintext mode', async () => {
  const encrypted = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, secure: true, utp: false })
  const plain = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  onTestFinished(async () => {
    await Promise.all(
      [encrypted, plain].map((c) => new Promise<void>((resolve) => c.destroy(resolve)))
    )
  })
  const seed = encrypted.seed(Buffer.from('test'), {
    name: 'file',
    store: MemoryChunkStore,
    announce: [],
  })
  await waitForEvent(seed, 'seed')
  const download = plain.add(seed.torrentFile!, { store: MemoryChunkStore })
  await waitForEvent(download, 'infoHash')
  const done = waitForEvent(download, 'done')
  download.addPeer(`127.0.0.1:${encrypted.torrentPort}`)
  await done
  expect(download.wires[0]!._peEnabled).toBe(false)
  expect(seed.wires[0]!._cryptoHandshakeDone).toBe(false)
})

test('private torrents preserve announce tiers when serialized', async () => {
  const tiers = [['https://a.invalid', 'https://b.invalid'], ['https://c.invalid']]
  const data = await new Promise<Uint8Array>((resolve, reject) => {
    createTorrent(
      Buffer.from('tiers'),
      { name: 'file', private: true, announceList: tiers },
      (err, buf) => (err ? reject(err) : resolve(buf!))
    )
  })
  const { client, discoveries } = simulatedClient()
  const torrent = client.add(data)
  await waitForEvent(torrent, 'ready')
  const first = discoveries[0]!
  expect(first.options.announce).toHaveLength(1)
  expect(tiers[0]).toContain(first.options.announce![0])
  first.events.emit('trackerError', new Error('first failed'))
  expect(discoveries[1]!.options.announce).toEqual(
    tiers[0]!.filter((url) => url !== first.options.announce![0])
  )
  discoveries[1]!.events.emit('trackerError', new Error('second failed'))
  expect(discoveries[2]!.options.announce).toEqual(tiers[1])
  const encoded = (
    bencode.decode(Buffer.from(torrent.torrentFile!)) as { 'announce-list': Uint8Array[][] }
  )['announce-list']
  expect(
    encoded.map((tier: Uint8Array[]) => tier.map((url) => Buffer.from(url).toString()))
  ).toEqual(tiers)
})

test('public tracker failover keeps connected peers', async () => {
  const { client, sockets, discoveries } = simulatedClient()
  const announce = ['https://first.invalid', 'https://backup.invalid']
  const torrent = client.add({
    ...fixtures.leaves.parsedTorrent!,
    announce,
    announceList: announce.map((url) => [url]),
  })
  await waitForEvent(torrent, 'ready')
  const first = discoveries[0]!
  expect(first.options.announce).toEqual(announce.slice(0, 1))
  first.events.emit('peer', '192.0.2.1:6881', 'tracker')
  first.events.emit('trackerError', new Error('tracker failed'))
  expect(discoveries[1]!.options.announce).toEqual(announce.slice(1))
  expect(sockets[0]!.destroy).not.toHaveBeenCalled()
})

test('verified hybrid torrents discover both swarm IDs', async () => {
  const { client, discoveries } = simulatedClient()
  const data = await new Promise<Uint8Array>((resolve, reject) => {
    createTorrent(
      Buffer.from('hybrid'),
      { name: 'test', protocolVersion: 'hybrid', announce: [] },
      (err, buf) => (err ? reject(err) : resolve(buf!))
    )
  })
  const torrent = client.add(data)
  await waitForEvent(torrent, 'ready')
  expect(discoveries[0]!.options).toMatchObject({
    infoHash: torrent.infoHash,
    infoHashV2Truncated: torrent.infoHashV2.slice(0, 40),
  })
  expect(await client.get(torrent.infoHashV2.slice(0, 40))).toBe(torrent)
})

test('private creation omits default trackers and discovery never enables LSD', async () => {
  const { client, discoveries } = simulatedClient()
  const data = await new Promise<Uint8Array>((resolve, reject) => {
    createTorrent(Buffer.from('private'), { name: 'file', private: true }, (err, buf) =>
      err ? reject(err) : resolve(buf!)
    )
  })
  const torrent = client.add(data)
  await waitForEvent(torrent, 'ready')
  expect(discoveries[0]!.options).toMatchObject({ announce: [], lsd: false, dht: false })
  expect(torrent.addPeer('192.0.2.1:6881')).toBe(false)
})

test('private failover retires old peers and ignores stale tracker events', async () => {
  const { client, sockets, discoveries } = simulatedClient()
  const announce = ['https://first.invalid', 'https://backup.invalid']
  const torrent = client.add({ ...fixtures.leaves.parsedTorrent!, private: true, announce })
  await waitForEvent(torrent, 'ready')
  const first = discoveries[0]
  expect.assert(first)
  expect(first.options.announce).toEqual(announce.slice(0, 1))
  first.events.emit('peer', '192.0.2.1:6881', 'tracker')
  first.events.emit('trackerError', new Error('tracker failed'))
  expect(discoveries[1]!.options.announce).toEqual(announce.slice(1))
  expect(sockets[0]!.destroy).toHaveBeenCalled()
  first.events.emit('peer', '192.0.2.2:6881', 'tracker')
  expect(sockets).toHaveLength(1)
})

test('pending dials consume slots and release each slot exactly once', async () => {
  const { client, sockets } = simulatedClient()
  const torrent = client.add(fixtures.leaves.torrent!)
  await waitForEvent(torrent, 'ready')
  for (let i = 1; i <= 8; i++) torrent.addPeer('192.0.2.' + i + ':6881')
  expect(sockets).toHaveLength(2)
  sockets[0]!.emit('error', new Error('refused'))
  sockets[0]!.emit('close')
  expect(sockets).toHaveLength(3)
  sockets[1]!.emit('close')
  expect(sockets).toHaveLength(4)
})

test('stream URL and index round-trip reserved characters, ranges and HEAD', async () => {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  onTestFinished(() => new Promise<void>((resolve) => client.destroy(resolve)))
  const torrent = client.seed(Buffer.from('12345678'), {
    name: 'тест ?#%.txt',
    announce: [],
    store: MemoryChunkStore,
  })
  await waitForEvent(torrent, 'seed')
  const file = torrent.files[0]
  expect.assert(file)
  expect((await file.arrayBuffer({ end: 0 })).byteLength).toBe(1)
  const server = client.createServer()
  await once(server.listen(0, '127.0.0.1'), 'listening')
  const host = 'http://127.0.0.1:' + server.address()!.port
  const url = host + file.streamURL
  expect(file.streamURL).toContain(encodeURIComponent(file.name))
  expect(await (await fetch(new URL('.', url))).text()).toContain(file.streamURL)
  const one = await fetch(url, { headers: { Range: 'bytes=0-0' } })
  expect(one.status).toBe(206)
  expect(await one.text()).toBe('1')
  const outside = await fetch(url, { headers: { Range: 'bytes=8-' } })
  expect(outside.status).toBe(416)
  expect(outside.headers.get('content-range')).toBe('bytes */8')
  expect(await outside.text()).toBe('')
  expect((await fetch(url, { method: 'HEAD' })).headers.get('content-length')).toBe('8')
  expect((await fetch(url + '%')).status).toBe(400)
})

test('directory web seeds escape segments and use file-relative ranges', async () => {
  const fetcher = vi.fn<typeof fetch>(async () => new Response('abc', { status: 206 }))
  vi.stubGlobal('fetch', fetcher)
  onTestFinished(() => {
    vi.unstubAllGlobals()
  })
  const files = [{ path: 'dir/a?#%.txt', offset: 0, length: 3 }]
  const web = new WebConn('http://web.invalid/root/?token=test', {
    files,
    pieceLength: 16384,
  } as never)
  onTestFinished(() => {
    web.destroy()
  })
  await web.httpRequest(0, 0, 3, (err) => expect(err).toBeNull())
  expect(fetcher).toHaveBeenCalledWith(
    'http://web.invalid/root/dir/a%3F%23%25.txt?token=test',
    expect.anything()
  )
  files.push({ path: 'dir/b', offset: 3, length: 3 }, { path: 'dir/c', offset: 6, length: 3 })
  await web.httpRequest(0, 3, 6, (err) => expect(err).toBeNull())
  expect(fetcher.mock.calls[1]).toMatchObject([
    'http://web.invalid/root/dir/b?token=test',
    { headers: { range: 'bytes=0-2' } },
  ])
})

test('startup checks each piece once within the filesystem concurrency limit', async () => {
  const { client } = simulatedClient()
  client.platform.fsConcurrency = 2
  let active = 0
  let peak = 0
  const reads: number[] = []
  const torrent = client.add(fixtures.leaves.torrent, {
    storeCacheSlots: 0,
    preloadedStore: {
      get(index, _opts, cb) {
        reads.push(index)
        peak = Math.max(peak, ++active)
        queueMicrotask(() => {
          active--
          cb(new Error('missing piece'))
        })
      },
      put: vi.fn(),
      close: (cb) => cb(),
    },
  })
  await waitForEvent(torrent, 'ready')
  expect(peak).toBe(2)
  expect(active).toBe(0)
  expect(reads).toEqual([...torrent.pieces.keys()])
  expect(torrent.done).toBe(false)
})

test('load waits for pending writes and reports a late failure without marking pieces verified', async () => {
  const { client } = simulatedClient()
  const torrent = client.add(fixtures.leaves.torrent, {
    preloadedStore: {
      get: (_index, _opts, cb) => cb(new Error('missing')),
      put(index, _data, cb) {
        if (index === 0) setImmediate(() => cb(new Error('disk full')))
        else cb()
      },
      close: (cb) => cb(),
    },
  })
  await waitForEvent(torrent, 'ready')
  await expect(torrent.load([[fixtures.leaves.content!]])).rejects.toThrow('disk full')
  expect(torrent.done).toBe(false)
  expect(torrent.bitfield!.isEmpty()).toBe(true)
})
