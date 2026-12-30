import assert from 'node:assert/strict'
import { spawn, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'

import { Client, getAvailability } from '../../packages/node/dist/tracker/client.js'

const count = Number(process.env.ZT_SEED_COUNT ?? 1000)
assert(Number.isInteger(count) && count > 0 && count <= 100000)
const groups = Number(process.env.ZT_GROUPS ?? 1)
const copies = Number(process.env.ZT_COPIES ?? 1)
assert([groups, copies].every((n) => Number.isSafeInteger(n) && n >= 1))
assert(groups * copies <= 100 && groups * count <= 1000000 && groups * copies * count <= 5000000)
const server = spawn(process.argv[2] ?? './target/debug/z-torrent-tracker', [], {
  cwd: import.meta.dirname,
  env: { ...process.env, PORT: '0', ZT_BIND: '127.0.0.1' },
})
const limit = setTimeout(() => {
  server.kill()
  throw new Error('test timeout')
}, 90000)
const peer_id = 's'.repeat(20)
const info_hash = 'h'.repeat(20)
const hash = Buffer.from(info_hash).toString('hex')
const offer_id = 'o'.repeat(20)
const announce = { action: 'announce', event: 'started', peer_id, info_hash, left: 0 }
try {
  const [line] = await once(createInterface({ input: server.stderr }), 'line')
  const host = line.toString().match(/127\.0\.0\.1:\d+/)?.[0]
  assert(host, line.toString())
  const base = 'http://' + host
  const api = async (path, init) => (await fetch(base + path, init)).json()
  const availability = () => getAvailability(base, [hash, hash + '0'.repeat(24)])
  async function connect(path = '/') {
    const ws = new WebSocket('ws://' + host + path)
    const messages = []
    const wait = []
    ws.onmessage = (e) => {
      const msg = JSON.parse(e.data)
      if (wait.length) wait.shift()(msg)
      else messages.push(msg)
    }
    await once(ws, 'open')
    return {
      send: (msg) => ws.send(Buffer.isBuffer(msg) ? msg : JSON.stringify(msg)),
      read: () =>
        messages.length
          ? Promise.resolve(messages.shift())
          : new Promise((resolve) => wait.push(resolve)),
      close: () => ws.close(),
    }
  }
  const start = performance.now()
  const sessions = await Promise.all(
    Array.from({ length: groups * copies }, async (_, id) => {
      const seed = await connect('/v1/session')
      seed.send({
        action: 'hello',
        version: 1,
        port: 51234 + id,
        peer_id: id === 0 ? peer_id : String(id).padStart(20, '0'),
        tcp: true,
        utp: true,
        streaming: true,
      })
      assert.equal((await seed.read()).action, 'ready')
      for (let n = 0; n < count; n += 2048) {
        const size = Math.min(count - n, 2048)
        const frame = Buffer.alloc(1 + 20 * size)
        frame[0] = 1
        for (let i = 0; i < size; i++)
          frame.writeUInt32BE((id % groups) * count + n + i, 1 + 20 * i)
        if (n === 0 && id % groups === 0) frame.write(info_hash, 1)
        seed.send(frame)
        assert.deepEqual(await seed.read(), { action: 'ack', op: 1, count: size })
      }
      return seed
    })
  )
  const [seed, ...extra] = sessions
  const elapsed = performance.now() - start
  const rss = execFileSync('ps', ['-o', 'rss=', '-p', String(server.pid)])
    .toString()
    .trim()
  const stats = await api('/stats.json')
  assert.equal(stats.memberships, count * sessions.length)
  assert.equal(stats.torrents, count * groups)
  const samples = []
  for (let i = 0; i < 100; i++) {
    const before = performance.now()
    assert.equal((await availability())[hash].seeds, copies)
    samples.push(performance.now() - before)
  }
  console.log({
    torrents: stats.torrents,
    memberships: stats.memberships,
    sockets: stats.sockets,
    elapsedMs: Math.round(elapsed),
    rssKiB: Number(rss),
    availabilityP95Ms: samples.sort((a, b) => a - b)[94].toFixed(2),
  })
  for (const socket of extra) socket.close()
  if (extra.length) {
    for (let i = 0; i < 300; i++) {
      const metrics = await (await fetch(base + '/metrics')).text()
      if (metrics.includes('zt_tracker_memberships ' + count + '\n')) break
      await sleep(50)
    }
    assert.equal((await api('/stats.json')).memberships, count)
  }
  for (const value of Object.values(await availability()))
    assert.deepEqual(value, { seeds: 1, webrtc: 1 })
  for (const url of [base + '/announce', 'udp://' + host + '/announce']) {
    const client = new Client({
      announce: [url],
      peerId: Buffer.from('r'.repeat(20)),
      port: 54321,
      infoHash: hash,
    })
    client.on('warning', (error) => {
      throw error
    })
    const found = once(client, 'peer')
    client.start({ left: 42 })
    assert.equal((await found)[0], '127.0.0.1:51234')
    const demand = await seed.read()
    assert.equal(demand.action, 'demand')
    assert.equal(demand.peer, '127.0.0.1:54321')
    const stats = once(client, 'scrape')
    client.scrape({ infoHash: hash })
    assert.equal((await stats)[0].complete, 1)
    const stopped = once(client, 'update')
    client.stop()
    await stopped
    await new Promise((resolve) => client.destroy(resolve))
  }
  const guest = await connect()
  const remote = 'g'.repeat(20)
  guest.send({
    ...announce,
    peer_id: remote,
    left: 42,
    offers: [{ offer_id, offer: { type: 'offer', sdp: 'test' } }],
  })
  assert.equal((await guest.read()).complete, 1)
  assert.equal((await seed.read()).offer.sdp, 'test')
  seed.send({ ...announce, to_peer_id: remote, offer_id, answer: { type: 'answer', sdp: 'ok' } })
  assert.equal((await guest.read()).answer.sdp, 'ok')
  guest.send({
    ...announce,
    peer_id: remote,
    to_peer_id: peer_id,
    offer_id,
    candidate: { candidate: 'test' },
  })
  assert.equal((await seed.read()).candidate.candidate, 'test')
  seed.send(Buffer.concat([Buffer.of(2), Buffer.from(info_hash)]))
  assert.equal((await seed.read()).op, 2)
  assert.equal((await availability())[hash].seeds, 0)
  const old = await connect()
  old.send(announce)
  await old.read()
  const next = await connect('/announce')
  next.send(announce)
  await next.read()
  old.send(announce)
  assert.equal((await old.read())['failure reason'], 'session superseded')
  seed.send(Buffer.concat([Buffer.of(1), Buffer.from(info_hash), Buffer.alloc(20, 255)]))
  assert.deepEqual(await seed.read(), { action: 'ack', op: 1, count: 2, failed: [0] })
  old.close()
  seed.close()
  await sleep(100)
  guest.send({
    ...announce,
    peer_id: remote,
    left: 42,
    offers: [{ offer_id, offer: { type: 'offer', sdp: 'new' } }],
  })
  assert.equal((await guest.read()).complete, 1)
  assert.equal((await next.read()).offer.sdp, 'new')
  guest.close()
  next.close()
  for (let i = 0; i < 100 && (await api('/stats.json')).memberships; i++) await sleep(20)
  assert.equal((await api('/stats.json')).torrents, 0)
  const clients = []
  try {
    const registered = Array.from({ length: count }, (_, id) => {
      const client = new Client({
        announce: [base + '/announce', 'ws://' + host],
        peerId: Buffer.from(peer_id),
        port: 51234,
        library: true,
        infoHash: id === 0 ? hash : id.toString(16).padStart(40, '0'),
      })
      clients.push(client)
      const ack = once(client, 'update')
      client.start({ left: 0 })
      return ack
    })
    await Promise.all(registered)
    const snapshot = await api('/stats.json')
    assert.equal(snapshot.sockets, 1)
    assert.equal(snapshot.memberships, count)
    assert.deepEqual((await getAvailability(base, [hash]))[hash], { seeds: 1, webrtc: 1 })
    clients[0].stop()
    for (let i = 0; i < 100 && (await availability())[hash].seeds; i++) await sleep(20)
    assert.equal((await api('/stats.json')).memberships, count - 1)
    console.log({ jsRegistrations: count, sockets: snapshot.sockets })
  } finally {
    for (const client of clients) client.destroy()
  }
  for (let i = 0; i < 100 && (await api('/stats.json')).memberships; i++) await sleep(20)
  assert.equal((await api('/stats.json')).memberships, 0)
  console.log('HTTP, UDP, WebTorrent, batch, demand, availability, reconnect and cleanup passed')
} finally {
  clearTimeout(limit)
  server.kill()
}
