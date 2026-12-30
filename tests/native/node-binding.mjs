import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { createClient, NativeSession, ZTorrent } from '../../packages/node/dist/index.js'

const local = { dht: false, tracker: false, lsd: false, utp: false, natUpnp: false, natPmp: false }
const wait = (obj, event) => once(obj, event, { signal: AbortSignal.timeout(8000) })
const close = (client) => new Promise((resolve) => client.destroy(resolve))

async function transfer(from, to, protocolVersion, magnet = false, utp = false) {
  const root = await mkdtemp(join(tmpdir(), 'zt-binding-'))
  const native = utp ? { tcp: false, utp_fast_start: true, utp_hybrid: from === 'rust' } : {}
  const source = createClient({ ...local, engine: from, utp, native })
  const target = createClient({ ...local, engine: to, utp, native: { ...native, root } })
  try {
    assert.equal(source.engine, from)
    const data = randomBytes(32768 * 10 + 13)
    const seed = source.seed(data, {
      name: 'sample.bin',
      pieceLength: 32768,
      announce: [],
      protocolVersion,
    })
    await wait(seed, 'seed')
    const copy = target.add(magnet ? seed.magnetURI : seed.torrentFile, { path: root })
    const done = wait(copy, 'done')
    const ready = wait(copy, 'ready')
    copy.once(magnet ? 'infoHash' : 'ready', () => copy.addPeer('127.0.0.1:' + source.torrentPort))
    await ready
    assert.equal(copy.infoHash, seed.infoHash)
    assert.equal(copy.version, protocolVersion)
    assert.equal(await target.get(copy.infoHash), copy)
    const file = copy.files[0]
    const range = await file.arrayBuffer({ start: 32761, end: 70000 })
    assert.deepEqual(Buffer.from(range), data.subarray(32761, 70001))
    await done
    assert.equal(copy.progress, 1)
    assert.deepEqual(Buffer.from(await file.arrayBuffer()), Buffer.from(data))
    const parts = []
    for await (const chunk of file.stream({ start: 8, end: 17 })) parts.push(chunk)
    assert.deepEqual(Buffer.concat(parts), data.subarray(8, 18))
    // Keep the Rust peer online until utp-native has finished its FIN exchange.
    if (utp && from === 'js') await close(source)
    await new Promise((resolve, reject) => target.remove(copy.infoHash, resolve).catch(reject))
    assert.equal(await target.get(copy.infoHash), null)
    console.log(
      from,
      'to',
      to,
      protocolVersion,
      utp ? 'µTP' : 'TCP',
      magnet ? 'magnet' : 'metainfo',
      'passed'
    )
  } finally {
    if (!target.destroyed) await close(target)
    if (!source.destroyed) await close(source)
    await rm(root, { recursive: true, force: true })
  }
}

async function nativeEntry() {
  const native = await import('../../packages/node/dist/native.js')
  assert.equal(native.NativeSession, NativeSession)
  const root = await mkdtemp(join(tmpdir(), 'zt-feed-'))
  const publisher = native.createClient({
    ...local,
    tracker: { dnsPreferences: true },
    native: { root },
  })
  try {
    const data = randomBytes(128)
    const seed = publisher.seed(data, { name: 'file', announce: [] })
    await wait(seed, 'seed')
    const renamed = Buffer.from(seed.torrentFile)
    const pos = renamed.indexOf('4:name4:file')
    assert.ok(pos >= 0)
    renamed.write('copy', pos + '4:name4:'.length)
    const meta = Buffer.concat([
      renamed.subarray(0, -1),
      Buffer.from('7:similarl20:'),
      Buffer.from(seed.infoHash, 'hex'),
      Buffer.from('ee'),
    ])
    const copy = publisher.add(meta)
    await wait(copy, 'ready')
    assert.equal(copy.reusedBytes, data.length)
    assert.equal(copy.received, 0)
    assert.deepEqual(Buffer.from(await copy.files[0].arrayBuffer()), data)
    const dir = join(root, 'head')
    await mkdir(dir)
    await writeFile(join(dir, 'file.torrent'), seed.torrentFile)
    const head = publisher.seed(dir, { announce: [], feed: { items: ['file.torrent'] } })
    await wait(head, 'seed')
    assert.deepEqual(head.feed.items, [0])
    assert.equal(head.files[0].attributes.sha1.length, 40)
    assert.deepEqual(await head.feedItem(0), seed.torrentFile)
    const js = new ZTorrent({ ...local, tcpHost: '127.0.0.1' })
    try {
      const feed = js.seed(dir, { announce: [], feed: { items: ['file.torrent'] } })
      await wait(feed, 'seed')
      assert.equal(feed.infoHash, head.infoHash)
      assert.deepEqual(feed.feed, head.feed)
      assert.deepEqual(Buffer.from(await feed.feedItem(0)), Buffer.from(seed.torrentFile))
    } finally {
      await close(js)
    }
  } finally {
    await close(publisher)
    await rm(root, { recursive: true, force: true })
  }
  assert.throws(() => native.createClient({ engine: 'js' }), /only supports Rust/)
  const client = native.createClient({
    ...local,
    dht: true,
    utp: true,
    native: { dht_read_only: true, bootstrap: [], super_seed: true, utp_fast_start: true },
  })
  try {
    assert.equal(client.engine, 'rust')
    await wait(client, 'ready')
    assert.equal((await client.session.call({ op: 'info' })).dht.read_only, true)
    assert.equal(await client.dhtScrape('00'.repeat(20)), null)
    await assert.rejects(
      client.trackerScrape('http://127.0.0.1/announce', ['00'.repeat(20)]),
      /trackers disabled/
    )
    const torrent = client.seed(randomBytes(65536), {
      name: 'stats.bin',
      pieceLength: 16384,
      announce: [],
    })
    await wait(torrent, 'seed')
    assert.equal(torrent.superSeed, true)
    const plain = await client.session.call({ op: 'events' })
    assert.equal(plain.torrents, undefined)
    const page = await client.session.call({
      op: 'events',
      after: plain.cursor,
      include_stats: true,
    })
    assert.equal(page.cursor, plain.cursor)
    assert.deepEqual(
      page.torrents,
      (await client.session.call({ op: 'list' })).map(({ id, stats }) => ({ id, stats }))
    )
    torrent.deselect(1, 1)
    torrent.invalidatePiece(1)
    await torrent.read(0, 0, 1)
    const status = await client.session.call({ op: 'status', id: torrent.id })
    assert.equal(status.stats.partial_seed, true)
    assert.equal(status.stats.super_seed, false)
  } finally {
    await close(client)
  }
}

async function shutdown() {
  const root = await mkdtemp(join(tmpdir(), 'zt-native-'))
  try {
    const session = await NativeSession.open({
      root,
      listen: '127.0.0.1:0',
      dht: false,
      trackers: false,
    })
    session.subscribe(() => assert.fail('Unexpected wakeup without torrents'))
    assert.throws(() => session.subscribe(() => {}))
    const wait = session.call({ op: 'events', wait: true })
    const cancelled = assert.rejects(wait, { code: -6 })
    await new Promise((resolve) => setTimeout(resolve, 30))
    await Promise.all([session.close(), session.close(), cancelled])
    await assert.rejects(session.call({ op: 'info' }), /closed/)
    assert.throws(() => session.subscribe(() => {}), /closed/)
    console.log('Async wait and shutdown passed')
  } finally {
    await rm(root, { recursive: true, force: true })
  }
}

await shutdown()
await nativeEntry()
const js = createClient(local)
assert.ok(js instanceof ZTorrent)
await close(js)
if (ZTorrent.UTP_SUPPORT) {
  await transfer('js', 'rust', 'v1', false, true)
  await transfer('rust', 'js', 'v1', false, true)
}
for (const version of ['v1', 'v2', 'hybrid']) {
  for (const [from, to] of [
    ['rust', 'rust'],
    ['js', 'rust'],
    ['rust', 'js'],
  ]) {
    await transfer(from, to, version)
  }
}
for (const version of ['v1', 'v2', 'hybrid']) {
  await transfer('js', 'rust', version, true)
  await transfer('rust', 'js', version, true)
}

async function lifecycle() {
  const dir = await mkdtemp(join(tmpdir(), 'zt-restart-'))
  const settings = {
    ...local,
    engine: 'rust',
    native: { root: join(dir, 'files'), state_dir: join(dir, 'state'), fast_resume: true },
  }
  const seed = createClient({ ...local, engine: 'rust' })
  let client = createClient(settings)
  const data = randomBytes(65536)
  try {
    const source = seed.seed(data, { name: 'restart.bin', announce: [], pieceLength: 16384 })
    await wait(source, 'seed')
    const copy = client.add(source.torrentFile, { paused: true })
    await wait(copy, 'ready')
    assert.ok(copy.paused)
    const session = client.session
    const call = session.call.bind(session)
    let reads = 0
    session.call = (command, ...args) => {
      assert.notEqual(command.op, 'list', 'Stats should arrive with the events')
      if (command.op === 'events') reads++
      return call(command, ...args)
    }
    await new Promise((resolve) => setTimeout(resolve, 100))
    const initial = reads
    await new Promise((resolve) => setTimeout(resolve, 800))
    assert.equal(reads, initial, 'Idle clients should not poll')
    const events = []
    client.on('nativeEvent', (event) => events.push(event))
    copy.deselect(1, 3)
    copy.addPeer('127.0.0.1:' + seed.torrentPort)
    const done = wait(copy, 'done')
    copy.resume()
    await done
    assert.equal(copy.downloaded, 16384)
    assert.ok(events.some((e) => e.type === 'resumed'))
    assert.equal(new Set(events.map((e) => e.seq)).size, events.length)
    await close(client)
    client = createClient(settings)
    await wait(client, 'ready')
    const restored = await client.get(source.magnetURI)
    assert.equal(restored.downloaded, 16384)
    const finished = wait(restored, 'done')
    restored.select(1, 3, 1)
    restored.critical(1, 1)
    await finished
    assert.deepEqual(Buffer.from(await restored.files[0].arrayBuffer()), data)
    assert.equal(client.throttleDownload(1), false)
    console.log('Pause, partial download, restore, selection and critical passed')
  } finally {
    await close(seed)
    if (!client.destroyed) await close(client)
    await rm(dir, { recursive: true, force: true })
  }
}
await lifecycle()
