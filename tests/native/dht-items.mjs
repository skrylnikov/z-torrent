import assert from 'node:assert/strict'
import { createHash, generateKeyPairSync, randomBytes, sign, verify } from 'node:crypto'
import { once } from 'node:events'
import { mock } from 'node:test'
import { setTimeout as delay } from 'node:timers/promises'
import { promisify } from 'node:util'

import { ZTorrent } from '../../packages/node/dist/index.js'
import { DHT } from '../../packages/node/dist/dht.js'
import { createClient } from '../../packages/node/dist/native.js'

const clients = []
const wait = (obj, event) => once(obj, event, { signal: AbortSignal.timeout(10000) })
async function open(port, readOnly = false) {
  const client = createClient({
    tcpHost: '127.0.0.1',
    tracker: false,
    lsd: false,
    utp: false,
    natUpnp: false,
    natPmp: false,
    native: { bootstrap: ['127.0.0.1:' + port], dht_read_only: readOnly },
  })
  clients.push(client)
  await wait(client, 'ready')
  return client
}

const { privateKey, publicKey } = generateKeyPairSync('ed25519')
const key = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32).toString('hex')
const publication = { key, salt: 'ff0001', seq: 1, sign: (data) => sign(null, data, privateKey) }
const js = new DHT({
  bootstrap: false,
  verify: (sig, message, k) => k.toString('hex') === key && verify(null, message, publicKey, sig),
})
try {
  await new Promise((resolve) => js.listen(0, '127.0.0.1', resolve))
  const bridge = await open(js.address().port)
  const raw = Buffer.from('5:hello')
  for (const opts of [undefined, publication]) {
    const { hash } = await bridge.dhtPut(raw, opts)
    const result = await promisify(js.get.bind(js))(Buffer.from(hash, 'hex'))
    assert.equal(result.v.toString(), 'hello')
    const read = await bridge.dhtGet(hash, opts?.salt)
    assert.equal(read.value, raw.toString('hex'))
  }

  const empty = await bridge.dhtSample('127.0.0.1:' + js.address().port)
  assert.deepEqual(empty.samples, [])
  assert.equal(empty.num, 0)

  const node = new ZTorrent({
    dht: { bootstrap: false },
    tcpHost: '127.0.0.1',
    tracker: false,
    lsd: false,
    utp: false,
    natUpnp: false,
    natPmp: false,
  })
  clients.push(node)
  node.dht.addNode({ host: '127.0.0.1', port: js.address().port, id: js.nodeId })
  const shared = { ...publication, salt: 'ff0002' }
  const firstHash = randomBytes(20).toString('hex')
  const first = await node.publishUpdate(firstHash, shared)
  const waitValue = (promise) => Promise.race([promise, delay(6000, null, { ref: false })])
  const current = Promise.withResolvers()
  const advanced = Promise.withResolvers()
  const stopRevision = bridge.subscribeUpdate(first.magnet + '&dn=topic', (revision) => {
    if (revision.seq === 1) current.resolve(revision)
    if (revision.seq === 2) advanced.resolve(revision)
  })
  assert.equal((await waitValue(current.promise))?.hash, firstHash)
  const initial = Promise.withResolvers()
  const pushed = Promise.withResolvers()
  // Listen on the overlay alone so a mainline lookup cannot satisfy this assertion.
  const stopPush = node.dht.subscribeTopic(
    Buffer.from(key, 'hex'),
    Buffer.from(shared.salt, 'hex'),
    (hash, seq) => {
      if (seq === 1) initial.resolve(hash)
      if (seq === 2) pushed.resolve(hash)
    }
  )
  const secondHash = randomBytes(32).toString('hex')
  const subscribed = await Promise.race([initial.promise, delay(5000, null, { ref: false })])
  assert.equal(subscribed, firstHash)
  mock.timers.enable({ apis: ['setTimeout'] })
  try {
    const second = await bridge.publishUpdate(secondHash, {
      ...shared,
      seq: 2,
      cas: 1,
      republish: true,
    })
    assert.equal(second.magnet, first.magnet)
    const update = await Promise.race([pushed.promise, delay(5000, null, { ref: false })])
    stopPush()
    assert.equal(update, secondHash)
    const nextRevision = await waitValue(advanced.promise)
    assert.equal(nextRevision?.hash, secondHash)
    assert.equal(new URL(nextRevision.magnet).searchParams.get('xt'), 'urn:btmh:1220' + secondHash)
    assert.equal(new URL(nextRevision.magnet).searchParams.get('dn'), 'topic')
    stopRevision()
    const refreshed = wait(js, 'put')
    mock.timers.tick(3_600_000)
    const [target, value] = await refreshed
    assert.equal(target.toString('hex'), second.hash)
    assert.equal(value.ih.toString('hex'), secondHash)
    bridge.stopRepublishing(second.hash)
  } finally {
    mock.timers.reset()
  }
  assert.equal((await node.resolveUpdate(first.magnet)).hash, secondHash)

  const structured = Buffer.from('d1:\xffli9007199254740993e3:abcee', 'latin1')
  const arbitrary = { ...publication, salt: 'ff0003', topic: true }
  const publicKeyBytes = Buffer.from(key, 'hex')
  const salt = Buffer.from(arbitrary.salt, 'hex')
  const target = createHash('sha1').update(publicKeyBytes).update(salt).digest()
  const ready = Promise.withResolvers()
  const onAnnounce = (_, hash) => {
    if (hash.equals(target)) ready.resolve(true)
  }
  js.on('announce', onAnnounce)
  const received = Promise.withResolvers()
  const delivered = []
  const leave = bridge.dht.subscribeItem(publicKeyBytes, salt, (value, seq, sig) => {
    delivered.push(seq)
    received.resolve({ value, sig })
  })
  assert.equal(
    await waitValue(ready.promise),
    true,
    'native subscription did not announce before publication'
  )
  js.off('announce', onAnnounce)
  const published = await node.dhtPut(structured, arbitrary)
  const firstItem = await waitValue(received.promise)
  assert.deepEqual(firstItem?.value, structured)
  const record = await bridge.dhtGet(published.hash, arbitrary.salt)
  assert.equal(record.value, structured.toString('hex'))
  assert.equal(firstItem.sig.toString('hex'), record.sig)
  firstItem.value.fill(0)
  const replay = Promise.withResolvers()
  const nativeUpdate = Promise.withResolvers()
  const stopSecond = bridge.dht.subscribeItem(publicKeyBytes, salt, (value, seq) => {
    if (seq === 1) replay.resolve(value)
    if (seq === 2) nativeUpdate.resolve(value)
  })
  assert.deepEqual(await waitValue(replay.promise), structured)
  leave()
  const observed = Promise.withResolvers()
  const firstSeen = Promise.withResolvers()
  const cancel = node.dht.subscribeItem(publicKeyBytes, salt, (value, seq) => {
    if (seq === 1) firstSeen.resolve(value)
    if (seq === 2) observed.resolve(value)
  })
  assert.deepEqual(await waitValue(firstSeen.promise), structured)
  const fromNative = Buffer.from('li-1e0:e')
  await bridge.dhtPut(fromNative, { ...arbitrary, seq: 2, cas: 1 })
  assert.deepEqual(await waitValue(observed.promise), fromNative, 'native push to JS')
  assert.deepEqual(await waitValue(nativeUpdate.promise), fromNative)
  assert.deepEqual(delivered, [1])
  stopSecond()
  cancel()
  assert.equal(bridge.torrents.length, 0)

  const router = await open(1)
  const { dht } = await router.session.call({ op: 'info' })
  const port = Number(dht.addr.split(':').at(-1))
  const writer = await open(port)
  const reader = await open(port, true)
  assert.throws(() => reader.dht.subscribeItem(publicKeyBytes, salt, () => {}), /writable/)
  const data = randomBytes(32768)
  const seed = writer.seed(data, { name: 'live.bin', protocolVersion: 'v1', announce: [] })
  await wait(seed, 'seed')
  const { magnet, hash } = await writer.publishUpdate(seed.infoHash, publication)
  assert.equal((await reader.dhtGet(hash, publication.salt)).seq, 1)
  assert.equal(await reader.dhtGet(hash, '00'), null)
  assert.equal((await reader.resolveUpdate(magnet)).hash, seed.infoHash)
  await assert.rejects(reader.dhtPut(raw), /read-only/)
  const copy = reader.add(magnet, { peers: ['127.0.0.1:' + writer.torrentPort] })
  await wait(copy, 'done')
  assert.equal(copy.infoHash, seed.infoHash)
  assert.deepEqual(Buffer.from(await copy.files[0].arrayBuffer()), data)
  // The writer, reader and BEP 50 bootstrap share the router's per-IP request budget.
  await delay(1100)
  const sample = await reader.dhtSample('127.0.0.1:' + port, seed.infoHash)
  assert.ok(sample.samples.includes(seed.infoHash))
  assert.ok(sample.samples.length <= sample.num)
  assert.equal(sample.id, dht.stats.id)
  assert.equal(sample.interval, 0)
  const fromRust = await js.sampleInfohashes('127.0.0.1:' + port, seed.infoHash)
  assert.equal(fromRust.id, sample.id)
  assert.ok(fromRust.samples.includes(seed.infoHash))
  await assert.rejects(reader.dhtSample('127.0.0.1:' + port, 'invalid'), /40 hex digits/)
  const v2 = writer.seed(data, { name: 'next.bin', protocolVersion: 'v2', announce: [] })
  await wait(v2, 'seed')
  const next = v2.infoHashV2
  assert.equal(next.length, 64)
  await writer.publishUpdate(next, { ...publication, seq: 2, cas: 1 })
  const updated = await reader.resolveUpdate(magnet)
  assert.equal(updated.hash, next)
  assert.equal(updated.magnet, 'magnet:?xt=urn:btmh:1220' + next)
  assert.equal(updated.seq, 2)
  assert.equal(copy.infoHash, seed.infoHash)
  const nextCopy = reader.add(magnet, { peers: ['127.0.0.1:' + writer.torrentPort] })
  await wait(nextCopy, 'done')
  assert.equal(nextCopy.infoHashV2, next)
  assert.deepEqual(Buffer.from(await nextCopy.files[0].arrayBuffer()), data)
  await assert.rejects(writer.publishUpdate(seed.infoHash, publication), /302/)
  console.log(
    'BEP 44 JS interop, signed BEP 46 magnet transfer, BEP 50 push and BEP 51 JS ↔ Rust passed'
  )
} finally {
  await Promise.all(clients.map((client) => new Promise((resolve) => client.destroy(resolve))))
  await new Promise((resolve) => js.destroy(resolve))
}
