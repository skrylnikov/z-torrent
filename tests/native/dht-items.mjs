import assert from 'node:assert/strict'
import { generateKeyPairSync, randomBytes, sign, verify } from 'node:crypto'
import { once } from 'node:events'
import { setTimeout as delay } from 'node:timers/promises'
import { promisify } from 'node:util'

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

  const router = await open(1)
  const { dht } = await router.session.call({ op: 'info' })
  const port = Number(dht.addr.split(':').at(-1))
  const writer = await open(port)
  const reader = await open(port, true)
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
  const next = randomBytes(20).toString('hex')
  await writer.publishUpdate(next, { ...publication, seq: 2, cas: 1 })
  const updated = await reader.resolveUpdate(magnet)
  assert.equal(updated.hash, next)
  assert.equal(updated.seq, 2)
  assert.equal(copy.infoHash, seed.infoHash)
  await assert.rejects(writer.publishUpdate(seed.infoHash, publication), /302/)
  console.log('BEP 44 JS interop, signed BEP 46 magnet transfer and update passed')
} finally {
  await Promise.all(clients.map((client) => new Promise((resolve) => client.destroy(resolve))))
  await new Promise((resolve) => js.destroy(resolve))
}
