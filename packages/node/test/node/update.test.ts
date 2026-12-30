import { createHash, generateKeyPairSync, sign } from 'node:crypto'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { expect, onTestFinished, test, vi } from 'vitest'

import { MemoryChunkStore } from '@z-torrent/core/utils'
import { DHT } from '@z-torrent/node/dht'

import { ZTorrent, type DhtPublication } from '../../dist/index.js'
import { encodeSigData, type KRpcMessage } from '../../src/dht/codec.js'
import { Rpc } from '../../src/dht/rpc.js'
import { DhtPublisher } from '../../src/dht/publisher.js'
import { LOCAL_CLIENT_OPTIONS, waitForEvent } from '../common.js'
import { createTorrentPromise } from '../create/helpers.js'

async function router(): Promise<DHT> {
  const server = new DHT({ bootstrap: false })
  onTestFinished(() => new Promise<void>((resolve) => server.destroy(resolve)))
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  return server
}

function client(server: DHT, readOnly = false): ZTorrent {
  const instance = new ZTorrent({
    ...LOCAL_CLIENT_OPTIONS,
    tcpHost: '127.0.0.1',
    utp: false,
    dht: { bootstrap: false, readOnly, timeout: 500 },
  })
  onTestFinished(() => new Promise<void>((resolve) => instance.destroy(resolve)))
  instance.dht!.addNode({ host: '127.0.0.1', port: server.address().port, id: server.nodeId })
  return instance
}

function publisher(): DhtPublication {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  return {
    key: publicKey.export({ format: 'der', type: 'spki' }).subarray(-32).toString('hex'),
    seq: 1,
    sign: async (data) => sign(null, data, privateKey),
  }
}

test('BEP 46 pins a selected feed revision and resolves a later update independently', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'zt-update-'))
  onTestFinished(() => rm(dir, { recursive: true, force: true }))
  const server = await router()
  const writer = client(server)
  const reader = client(server, true)
  const publication = { ...publisher(), salt: '00ff' }
  const child = await createTorrentPromise(Buffer.from('data'), { name: 'child', announce: [] })
  await writeFile(join(dir, 'a.torrent'), child)
  await writeFile(join(dir, 'b.torrent'), child)
  const seed = writer.seed(dir, { announce: [], feed: { items: ['a.torrent'] } })
  await waitForEvent(seed, 'seed')
  const first = await writer.publishUpdate(seed.infoHash, publication)
  expect(first.stored).toBeGreaterThan(0)
  const uri = first.magnet + '&dn=first&x.pe=127.0.0.1:' + writer.torrentPort
  const pinned = await reader.resolveUpdate(uri)
  expect(pinned).toMatchObject({ hash: seed.infoHash, seq: 1 })
  expect(pinned.magnet).not.toContain('btpk')
  expect(reader.torrents).toHaveLength(0)
  const copy = reader.add(uri, { store: MemoryChunkStore })
  await waitForEvent(copy, 'done')
  expect(Buffer.from(await copy.feedItem(0))).toEqual(Buffer.from(child))
  const next = writer.seed(dir, {
    announce: [],
    feed: { items: ['a.torrent', 'b.torrent'], prev: seed.magnetURI },
  })
  await waitForEvent(next, 'seed')
  const second = await writer.publishUpdate(next.infoHash, { ...publication, seq: 2, cas: 1 })
  expect(second.magnet).toBe(first.magnet)
  const observed = await new Promise<string>((resolve) => {
    const stop = reader.subscribeUpdate(copy.feed!.source!, (revision) => {
      stop()
      resolve(revision.hash)
    })
  })
  expect(observed).toBe(next.infoHash)
  expect(copy.infoHash).toBe(seed.infoHash)
  expect(copy.feed?.source).toBe(uri)
  expect(copy.feed?.items).toEqual([0])
  await expect(reader.publishUpdate(seed.infoHash, publication)).rejects.toThrow(/read-only/)
  await expect(
    writer.publishUpdate(seed.infoHash, { ...publication, seq: 3, cas: 1 })
  ).rejects.toThrow(/301/)
})

test('BEP 46 fetches a v2-only torrent with the full signed SHA-256', async () => {
  const server = await router()
  const writer = client(server)
  const reader = client(server, true)
  const data = Buffer.alloc(32769, 7)
  const seed = writer.seed(data, { name: 'v2.bin', protocolVersion: 'v2', announce: [] })
  await waitForEvent(seed, 'seed')
  const hash = seed.infoHashV2
  expect(hash).toHaveLength(64)
  const { magnet } = await writer.publishUpdate(hash, publisher())
  const uri = magnet + '&x.pe=127.0.0.1:' + writer.torrentPort
  const revision = await reader.resolveUpdate(uri)
  expect(revision.hash).toBe(hash)
  expect(new URL(revision.magnet).searchParams.get('xt')).toBe('urn:btmh:1220' + hash)
  const copy = reader.add(uri, { store: MemoryChunkStore })
  await waitForEvent(copy, 'done')
  expect(copy.infoHashV2).toBe(hash)
  expect(Buffer.from(await copy.files[0]!.arrayBuffer()).equals(data)).toBe(true)
})

test('BEP 46 rejects stale and conflicting signed records from other nodes', async () => {
  const publication = publisher()
  const reader = client(await router(), true)
  for (const [seq, hash, reason] of [
    [3, 'ab'.repeat(20), false],
    [2, 'ab'.repeat(20), true],
    [3, 'cd'.repeat(20), true],
    [4, 'ab'.repeat(32), false],
    [4, 'ab'.repeat(20) + 'cd'.repeat(12), true],
  ] as const) {
    const server = await router()
    const { magnet } = await client(server).publishUpdate(hash, { ...publication, seq })
    reader.dht!.addNode({ host: '127.0.0.1', port: server.address().port, id: server.nodeId })
    if (reason) await expect(reader.resolveUpdate(magnet)).rejects.toThrow(/Stale or conflicting/)
    else expect((await reader.resolveUpdate(magnet)).hash).toBe(hash)
    reader.dht!.removeNode(server.nodeId)
  }
})

test('BEP 46 validates signatures, private hashes and ambiguous magnets', async () => {
  const writer = client(await router())
  const pub = publisher()
  const hash = '01'.repeat(20)
  for (const invalid of ['ab'.repeat(21), 'ab'.repeat(31), 'zz'.repeat(32)]) {
    await expect(writer.publishUpdate(invalid, pub)).rejects.toThrow(/info hash/)
  }
  await expect(writer.publishUpdate(hash, { ...pub, sign: publisher().sign })).rejects.toThrow(
    /signature/
  )
  const uri = 'magnet:?xs=urn:btpk:' + pub.key
  for (const suffix of ['&s=1', '&s=00&s=01', '&xt=urn:btih:' + hash, '&xs=urn:btpk:' + pub.key]) {
    await expect(writer.resolveUpdate(uri + suffix)).rejects.toThrow(/ambiguous/)
  }
  await expect(writer.resolveUpdate(uri)).rejects.toThrow(/No verified/)
  const secret = writer.seed(Buffer.from('secret'), {
    name: 'secret',
    protocolVersion: 'hybrid',
    private: true,
    announce: [],
    store: MemoryChunkStore,
  })
  await waitForEvent(secret, 'seed')
  await expect(writer.publishUpdate(secret.infoHash, pub)).rejects.toThrow(/private/)
  await expect(writer.publishUpdate(secret.infoHashV2, pub)).rejects.toThrow(/private/)
})

test('subscriptions skip repeats, retry errors and stop during an outstanding lookup', async () => {
  const reader = client(await router(), true)
  const uri = 'magnet:?xs=urn:btpk:' + publisher().key
  const hash = '01'.repeat(20)
  const first = { hash, seq: 0, magnet: 'magnet:?xt=urn:btih:' + hash }
  const pending = Promise.withResolvers<typeof first>()
  const lookup = vi
    .spyOn(reader, 'resolveUpdate')
    .mockResolvedValueOnce(first)
    .mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValueOnce(first)
    .mockResolvedValueOnce({ ...first, seq: 1 })
    .mockReturnValue(pending.promise)
  const notify = vi.fn()
  const warning = vi.fn<(error: Error) => void>()
  reader.on('warning', warning)
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    expect(() => reader.subscribeUpdate(first.magnet, notify)).toThrow(/source/)
    expect(() => reader.subscribeUpdate(uri, notify, 1)).toThrow(/interval/)
    const stop = reader.subscribeUpdate(uri, notify, 60_000)
    await vi.advanceTimersByTimeAsync(0)
    expect(notify).toHaveBeenCalledWith(first)
    await vi.advanceTimersByTimeAsync(360_000)
    expect(warning).toHaveBeenCalledWith(new Error('offline'))
    expect(notify).toHaveBeenCalledTimes(2)
    expect(notify).toHaveBeenLastCalledWith({ ...first, seq: 1 })
    expect(lookup).toHaveBeenCalledTimes(5)
    stop()
    pending.resolve({ ...first, seq: 2 })
    await vi.advanceTimersByTimeAsync(60_000)
    expect(notify).toHaveBeenCalledTimes(2)
    expect(lookup).toHaveBeenCalledTimes(5)
  } finally {
    vi.useRealTimers()
  }
})

test('destroy cancels subscription timers and prevents new subscriptions', async () => {
  const reader = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  const uri = 'magnet:?xs=urn:btpk:' + publisher().key
  const lookup = vi.spyOn(reader, 'resolveUpdate').mockRejectedValue(new Error('offline'))
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    reader.subscribeUpdate(uri, vi.fn())
    await vi.advanceTimersByTimeAsync(0)
    reader.destroy()
    await vi.advanceTimersByTimeAsync(900_000)
    expect(lookup).toHaveBeenCalledTimes(1)
    expect(() => reader.subscribeUpdate(uri, vi.fn())).toThrow(/destroyed/)
  } finally {
    vi.useRealTimers()
  }
})

test('BEP 44 publishes byte strings and refreshes an immutable copy until stopped', async () => {
  const server = await router()
  const writer = client(server)
  const value = Buffer.from('5:hello')
  const put = vi.spyOn(writer.dht!, 'put')
  await expect(writer.dhtPut(Buffer.from('4:hello'))).rejects.toThrow(/bencoded/)
  await expect(writer.dhtPut(Buffer.alloc(1001))).rejects.toThrow(/large/)
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    const { hash } = await writer.dhtPut(value, { republish: true })
    value.fill(0)
    const received = waitForEvent(server, 'put')
    await vi.advanceTimersByTimeAsync(3_600_000)
    await received
    expect(put).toHaveBeenLastCalledWith({ v: Buffer.from('hello') }, expect.any(Function))
    writer.stopRepublishing(hash)
    put.mockClear()
    await vi.advanceTimersByTimeAsync(3_600_000)
    expect(put).not.toHaveBeenCalled()
  } finally {
    vi.useRealTimers()
  }
})

test('BEP 46 refreshes only the latest signed revision without signing again or reusing CAS', async () => {
  const server = await router()
  const writer = client(server)
  const pub = { ...publisher(), salt: 'ff', republish: true }
  const signOnce = vi.fn(pub.sign)
  const put = vi.spyOn(writer.dht!, 'put')
  const warning = vi.fn<(error: Error) => void>()
  writer.on('warning', warning)
  // Advance only the publication clock. RPC timeouts must run on real UDP time.
  const timers = vi.spyOn(globalThis, 'setTimeout')
  const refresh = (): void => {
    const job = timers.mock.calls.findLast(([, delay]) => delay === 3_600_000)
    if (!job || typeof job[0] !== 'function') throw new Error('Missing publication timer')
    timers.mockClear()
    job[0]()
  }
  try {
    await writer.publishUpdate('01'.repeat(20), pub)
    await writer.publishUpdate('02'.repeat(20), { ...pub, sign: signOnce, seq: 2, cas: 1 })
    put.mockClear()
    const received = waitForEvent(server, 'put')
    refresh()
    await received
    expect(put).toHaveBeenCalledTimes(1)
    expect(put.mock.calls[0]![0]).toMatchObject({ seq: 2, salt: Buffer.from([255]) })
    expect(put.mock.calls[0]![0]).not.toHaveProperty('cas')
    expect(signOnce).toHaveBeenCalledTimes(1)
    await client(server).publishUpdate('03'.repeat(20), { ...pub, seq: 3, republish: false })
    expect(warning).not.toHaveBeenCalled()
    const stale = waitForEvent(writer, 'warning')
    refresh()
    await stale
    expect(warning.mock.calls[0]![0].message).toContain('stale')
    expect(timers.mock.calls.some(([, delay]) => delay === 3_600_000)).toBe(false)
    expect(put).toHaveBeenCalledTimes(1)
    expect(warning).toHaveBeenCalledTimes(1)
  } finally {
    timers.mockRestore()
  }
})

test('BEP 44 bounds scheduled records, retries after errors and clears timers on close', async () => {
  const write = vi.fn(async () => 1)
  const warn = vi.fn()
  const publisher = new DhtPublisher(write, async () => null, warn)
  vi.useFakeTimers()
  try {
    const put = (n: number) => publisher.put(Buffer.from([49, 58, n]), { republish: true })
    const pending = Array.from({ length: 128 }, (_, n) => put(n))
    await expect(put(128)).rejects.toThrow(/limit/)
    const results = await Promise.all(pending)
    for (const result of results.slice(1)) publisher.stop(result.hash)
    write.mockClear().mockRejectedValueOnce(new Error('offline'))
    await vi.advanceTimersByTimeAsync(7_200_000)
    expect(write).toHaveBeenCalledTimes(2)
    expect(warn).toHaveBeenCalledWith(new Error('offline'))
    publisher.close()
    expect(vi.getTimerCount()).toBe(0)
    await expect(put(1)).rejects.toThrow(/destroyed/)
  } finally {
    vi.useRealTimers()
  }
})

test('BEP 50 delivers a signed update before polling and leaves active downloads alone', async () => {
  const server = await router()
  const writer = client(server)
  const reader = client(server)
  const pub = { ...publisher(), salt: 'ff00' }
  const announced = waitForEvent(server, 'announce')
  const first = await writer.publishUpdate('01'.repeat(20), pub)
  await announced
  const lookup = vi.spyOn(reader, 'resolveUpdate')
  const revisions: number[] = []
  const stop = reader.subscribeUpdate(first.magnet, ({ seq }) => {
    revisions.push(seq)
  })
  await vi.waitFor(() => expect(revisions).toEqual([1]))
  await writer.publishUpdate('02'.repeat(20), { ...pub, seq: 2, cas: 1 })
  await vi.waitFor(() => expect(revisions).toEqual([1, 2]), { timeout: 4000 })
  expect(lookup).toHaveBeenCalledTimes(1)
  expect(reader.torrents).toHaveLength(0)
  stop()
  await writer.publishUpdate('03'.repeat(20), { ...pub, seq: 3, cas: 2 })
  expect(revisions).toEqual([1, 2])
})

test('BEP 50 enforces per-topic tokens, signatures, CAS, monotonicity and private torrent policy', async () => {
  const reader = client(await router())
  const secret = reader.seed(Buffer.from('secret'), {
    name: 'secret',
    private: true,
    announce: [],
    store: MemoryChunkStore,
  })
  await waitForEvent(secret, 'seed')
  const dht = reader.dht!
  if (!dht.listening) await waitForEvent(dht, 'listening')
  const sender = new Rpc({ bootstrap: false, timeout: 500 })
  onTestFinished(() => new Promise<void>((resolve) => sender.destroy(resolve)))
  const pub = publisher()
  const k = Buffer.from(pub.key, 'hex')
  const salt = Buffer.from('ab', 'hex')
  const c = createHash('sha1').update(k).update(salt).digest()
  const received = vi.fn()
  const stop = dht.subscribeTopic(k, salt, received)
  const node = { host: '127.0.0.1', port: dht.address().port }
  const query = (q: string, a: object, channel = c): Promise<KRpcMessage> =>
    new Promise((resolve, reject) => {
      sender.query(node, { c: channel, q, a }, (err, reply) =>
        err ? reject(err) : resolve(reply!)
      )
    })
  const otherSalt = Buffer.from([1])
  const other = createHash('sha1').update(k).update(otherSalt).digest()
  const leave = dht.subscribeTopic(k, otherSalt, vi.fn())
  const foreign = (await query('get', { target: other }, other)).r!.token!
  const token = (await query('get', { target: c })).r!.token!
  const item = async (ih: Buffer, seq: number) => {
    const v = { ih }
    const sig = await pub.sign(encodeSigData({ v, seq, salt }))
    return { k, seq, v, salt, sig, token }
  }
  const first = await item(Buffer.alloc(20, 1), 1)
  await expect(query('put', { ...first, token: foreign })).rejects.toThrow(/203/)
  await expect(query('put', { ...first, sig: Buffer.alloc(64) })).rejects.toThrow(/206/)
  await expect(query('put', { ...first, cas: 0 })).rejects.toThrow(/301/)
  expect(received).not.toHaveBeenCalled()
  await query('put', first)
  await expect(query('put', first)).rejects.toThrow(/302/)
  await expect(query('put', await item(Buffer.from(secret.infoHash, 'hex'), 2))).rejects.toThrow(
    /203/
  )
  expect(received).toHaveBeenCalledOnce()
  expect((await query('get', { target: c, seq: 1 })).r!.v).toBeUndefined()
  expect((await query('get', { target: c })).r!.v).toEqual(first.v)
  expect(dht.nodes.get(sender.id)).toBeNull()
  leave()
  stop()
})

test('BEP 50 preserves arbitrary BEP 44 bytes across a lookup and signed pushes', async () => {
  const server = await router()
  const writer = client(server)
  const reader = client(server)
  const pub = { ...publisher(), salt: 'ff0001', topic: true }
  const key = Buffer.from(pub.key, 'hex')
  const salt = Buffer.from(pub.salt, 'hex')
  const values = [
    Buffer.from('i9007199254740993e'),
    Buffer.from('d1:\xffli-2e3:abcee', 'latin1'),
    Buffer.concat([Buffer.from('996:'), Buffer.alloc(996, 0xff)]),
    Buffer.from('l1:ai0ee'),
  ]
  const signed = vi.fn(pub.sign)
  const announced = waitForEvent(server, 'announce')
  await writer.dhtPut(values[0]!, { ...pub, sign: signed })
  await announced
  const get = vi.spyOn(reader.dht!, 'get')
  const received: Buffer[] = []
  const signatures: Buffer[] = []
  const stop = reader.dht!.subscribeItem(key, salt, (value, seq, sig) => {
    received.push(value)
    signatures.push(sig)
    expect(seq).toBe(received.length)
  })
  const torrent = vi.fn()
  const leave = reader.dht!.subscribeTopic(key, salt, torrent)
  for (const [i, value] of values.entries()) {
    if (i) await writer.dhtPut(value, { ...pub, sign: signed, seq: i + 1, cas: i })
    await vi.waitFor(() => expect(received).toHaveLength(i + 1), { timeout: 4000 })
    expect(received[i]).toEqual(value)
    expect(signatures[i]).toEqual(Buffer.from(await signed.mock.results[i]!.value))
  }
  expect(torrent).not.toHaveBeenCalled()
  expect(get).toHaveBeenCalledOnce()
  received.at(-1)!.fill(0)
  signatures.at(-1)!.fill(0)
  const replay = vi.fn()
  const cancel = reader.dht!.subscribeItem(key, salt, replay)
  await vi.waitFor(() => expect(replay).toHaveBeenCalledOnce())
  expect(replay).toHaveBeenCalledWith(
    values.at(-1),
    4,
    Buffer.from(await signed.mock.results.at(-1)!.value)
  )
  stop()
  leave()
  cancel()
})

test('BEP 50 rejects noncanonical, truncated or oversized records', async () => {
  const writer = client(await router())
  const signer = publisher()
  const pub = { ...signer, sign: vi.fn(signer.sign), topic: true }
  for (const raw of [
    'i01e',
    'i-0e',
    'i1ei2e',
    'd1:bi1e1:ai2ee',
    'd1:ai1e1:ai2ee',
    'l2:a',
    '1:a0:',
    'l'.repeat(20) + 'e'.repeat(20),
  ]) {
    await expect(writer.dhtPut(Buffer.from(raw), pub)).rejects.toThrow(/bencoded|nesting/)
  }
  await expect(writer.dhtPut(Buffer.alloc(1001), pub)).rejects.toThrow(/too large/)
  expect(pub.sign).not.toHaveBeenCalled()
})
