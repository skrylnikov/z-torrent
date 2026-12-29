import { createSocket } from 'node:dgram'

import bencode from 'bencode'
import { expect, onTestFinished, test } from 'vitest'

import { DHT, type DHTOptions, type DHTPeer } from '../../src/dht/client.js'
import { decodeMessage, decodeNodes, encodePeer } from '../../src/dht/codec.js'
import { Rpc } from '../../src/dht/rpc.js'

const hash = Buffer.alloc(20, 7)
async function listen(options: DHTOptions = {}, host?: string): Promise<DHT> {
  const dht = new DHT({ bootstrap: false, timeout: 500, ...options })
  onTestFinished(() => new Promise<void>((resolve) => dht.destroy(resolve)))
  await new Promise<void>((resolve) =>
    host ? dht.listen(0, host, resolve) : dht.listen(0, resolve)
  )
  return dht
}

async function lookup(dht: DHT): Promise<DHTPeer[]> {
  const peers: DHTPeer[] = []
  dht.on('peer', (peer: DHTPeer) => peers.push(peer))
  await new Promise<void>((resolve, reject) =>
    dht.lookup(hash, (err) => (err ? reject(err) : resolve()))
  )
  return peers
}

test('BEP 32 keeps two endpoints and tokens for one node ID, announcing once per family', async () => {
  const server = await listen({ family: 'dual' })
  const port = server.address().port
  const publisher = await listen({ family: 'dual' })
  for (const host of ['127.0.0.1', '::1']) publisher.addNode({ host, port, id: server.nodeId })
  expect(publisher.nodes.toArray()).toHaveLength(2)
  await new Promise<void>((resolve, reject) =>
    publisher.announce(hash, 6881, (err) => (err ? reject(err) : resolve()))
  )
  for (const host of ['127.0.0.1', '::1']) {
    const reader = await listen({}, host)
    reader.addNode({ host, port, id: server.nodeId })
    expect(await lookup(reader)).toEqual([{ host, port: 6881 }])
  }
  expect(await lookup(publisher)).toHaveLength(2)
})

test('IPv4 bootstrap requests both families and follows nodes6 into IPv6', async () => {
  const v6 = await listen({}, '::1')
  const bridge = await listen({ family: 'dual' })
  bridge.addNode({ id: v6.nodeId, host: '::1', port: v6.address().port })
  const client = await listen({ family: 'dual', bootstrap: '127.0.0.1:' + bridge.address().port })
  if (!client.ready) await new Promise<void>((resolve) => client.once('ready', resolve))
  expect(client.nodes.get(v6.nodeId)?.host).toBe('::1')
  const ipv6 = await listen({ family: 6, bootstrap: '[::1]:' + v6.address().port })
  if (!ipv6.ready) await new Promise<void>((resolve) => ipv6.once('ready', resolve))
  expect(ipv6.nodes.get(v6.nodeId)?.host).toBe('::1')
})

test('BEP 32 honors want, defaults to the requesting family and caps replies', async () => {
  const server = await listen({ family: 'dual' })
  for (let n = 1; n <= 12; n++) {
    for (const host of ['127.0.0.1', '::1'])
      server.addNode({ id: Buffer.alloc(20, n), host, port: 6000 + n })
  }
  const socket = createSocket('udp6')
  onTestFinished(() => {
    socket.close()
  })
  for (const want of [undefined, ['n4'], ['n6'], ['n4', 'n6']]) {
    const reply = new Promise<Buffer>((resolve) => socket.once('message', resolve))
    socket.send(
      bencode.encode({
        t: 'x',
        y: 'q',
        q: 'find_node',
        a: { id: Buffer.alloc(20, 42), target: hash, ...(want ? { want } : {}) },
      }),
      server.address().port,
      '::1'
    )
    const data = await reply
    expect(data.length).toBeLessThanOrEqual(1024)
    const { r } = decodeMessage(data, 20)
    expect(r?.nodes?.length).toBe(want?.includes('n4') ? 8 * 26 : undefined)
    expect(r?.nodes6?.length).toBe(!want || want.includes('n6') ? 8 * 38 : undefined)
  }
  expect(decodeNodes(Buffer.alloc(39), 20, 6)).toEqual([])
})

test('mixed values skip malformed contacts without losing later peers', async () => {
  const server = new Rpc({ bootstrap: false })
  onTestFinished(() => new Promise<void>((resolve) => server.destroy(resolve)))
  await new Promise<void>((resolve) => server.bind(0, '127.0.0.1', resolve))
  server.on('query', (q, peer) =>
    server.response(peer, q, {
      values: [encodePeer('127.0.0.1', 11), Buffer.alloc(2), encodePeer('2001:db8::1', 22)],
    })
  )
  const client = await listen()
  client.addNode({ id: server.id, host: '127.0.0.1', port: server.address().port })
  expect(await lookup(client)).toEqual([
    { host: '127.0.0.1', port: 11 },
    { host: '2001:db8::1', port: 22 },
  ])
})

test('IPv6 get_peers fits 1024 bytes even with 100 cached peers', async () => {
  const server = new Rpc({ family: 6, bootstrap: false })
  onTestFinished(() => new Promise<void>((resolve) => server.destroy(resolve)))
  await new Promise<void>((resolve) => server.bind(0, '::1', resolve))
  const values = Array.from({ length: 100 }, (_, i) => encodePeer('::1', i + 1))
  server.on('query', (query, peer) => server.response(peer, query, { values, token: hash }, []))
  const socket = createSocket('udp6')
  onTestFinished(() => {
    socket.close()
  })
  const reply = new Promise<Buffer>((resolve) => socket.once('message', resolve))
  socket.send(
    bencode.encode({ t: 'test', y: 'q', q: 'get_peers', a: { id: hash, info_hash: hash } }),
    server.address().port,
    '::1'
  )
  const data = await reply
  expect(data.length).toBeLessThanOrEqual(1024)
  const { r } = decodeMessage(data, 20)
  expect(r?.values?.length).toBeGreaterThan(0)
  expect(r?.values).toEqual(values.slice(0, r?.values?.length))
})

test('IPv4-mapped TCP endpoints work with IPv4-only DHT and ignore IPv6 PORT', async () => {
  const server = await listen({ bindAddress: '127.0.0.1' })
  const client = await listen({ family: 4 })
  expect(client.supports('::1')).toBe(false)
  expect(client.supports('::ffff:127.0.0.1')).toBe(true)
  const learned = new Promise<DHTPeer>((resolve) => client.once('node', resolve))
  client.addNode({ host: '::ffff:127.0.0.1', port: server.address().port })
  expect((await learned).host).toBe('127.0.0.1')
})

test('BEP 33 scrapes both address families without joining the swarm or emitting peers', async () => {
  const server = await listen({ family: 'dual' })
  const publisher = await listen({ family: 'dual' })
  const reader = await listen({ family: 'dual', readOnly: true })
  const node = { port: server.address().port, id: server.nodeId }
  for (const host of ['127.0.0.1', '::1']) {
    publisher.addNode({ ...node, host })
    reader.addNode({ ...node, host })
  }
  let announces = 0
  let peers = 0
  server.on('announce', () => announces++)
  reader.on('peer', () => peers++)
  expect(await reader.scrape(hash)).toBeNull()
  for (const seed of [false, true]) {
    await new Promise<void>((resolve, reject) =>
      publisher.announce(hash, seed ? 6882 : 6881, (err) => (err ? reject(err) : resolve()), {
        seed,
      })
    )
    const stats = await reader.scrape(Buffer.concat([hash, Buffer.alloc(12)]))
    expect(stats).toEqual({ seeds: seed ? 2 : 0, peers: seed ? 0 : 2, responses: 2 })
  }
  expect(announces).toBe(4)
  expect(peers).toBe(0)
  await expect(reader.scrape(hash.toString('hex') + '!')).rejects.toThrow('Invalid')
})

test('BEP 33 dual-stack reply includes both filters and stays within the BEP 32 limit', async () => {
  const server = await listen({ family: 'dual' })
  const publisher = await listen({}, '::1')
  publisher.addNode({ host: '::1', port: server.address().port, id: server.nodeId })
  await new Promise<void>((resolve, reject) =>
    publisher.announce(hash, 6881, (err) => (err ? reject(err) : resolve()), { seed: true })
  )
  for (let n = 1; n <= 12; n++) {
    for (const host of ['127.0.0.1', '::1'])
      server.addNode({ id: Buffer.alloc(20, n), host, port: 6000 + n })
  }
  const socket = createSocket('udp6')
  onTestFinished(() => {
    socket.close()
  })
  const reply = new Promise<Buffer>((resolve) => socket.once('message', resolve))
  socket.send(
    bencode.encode({
      t: 'test',
      y: 'q',
      q: 'get_peers',
      a: { id: hash, info_hash: hash, scrape: 1, want: ['n4', 'n6'] },
    }),
    server.address().port,
    '::1'
  )
  const data = await reply
  expect(data.length).toBeLessThanOrEqual(1024)
  const { r } = decodeMessage(data, 20)
  expect(r?.BFsd).toHaveLength(256)
  expect(r?.BFpe).toEqual(Buffer.alloc(256))
  expect(r?.nodes?.length).toBeGreaterThan(0)
  expect(r?.nodes6?.length).toBeGreaterThan(0)
  expect(r?.values).toEqual([encodePeer('::1', 6881)])
})
