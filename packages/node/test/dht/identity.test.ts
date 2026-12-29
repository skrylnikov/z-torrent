import { EventEmitter } from 'node:events'
import type { Socket } from 'node:dgram'

import bencode from 'bencode'
import { expect, onTestFinished, test, vi } from 'vitest'

import { DHT } from '../../src/dht/client.js'
import { decodeMessage, encodePeer, type KRpcMessage } from '../../src/dht/codec.js'
import { AddressVotes, bindId, validId } from '../../src/dht/identity.js'
import { RoutingTable } from '../../src/dht/routing-table.js'
import { Rpc } from '../../src/dht/rpc.js'

test.each([
  ['124.31.75.21', 1, '5fbfbf'],
  ['21.75.31.124', 86, '5a3ce9'],
  ['65.23.51.170', 22, 'a5d432'],
  ['84.124.73.14', 65, '1b0321'],
  ['43.213.53.83', 90, 'e56f6c'],
] as const)('BEP 42 reference prefix for %s', (ip, r, prefix) => {
  const id = Buffer.alloc(20, r)
  Buffer.from(prefix, 'hex').copy(id)
  expect(validId(id, ip)).toBe(true)
  const other = Buffer.from(id)
  other[2] = other[2]! ^ 8
  expect(validId(other, ip)).toBe(false)
  expect(bindId(other, ip)).toEqual(id)
  expect(bindId(other, '::ffff:' + ip)).toEqual(id)
  expect(bindId(other, '127.0.0.1')).toBe(other)
})

test('IPv6 binds only the high 64 bits and preserves the other routing family', () => {
  const base = Buffer.alloc(20, 4)
  const table = new RoutingTable(base, 2)
  const ip = '2606:4700:4700::1111'
  const bound = bindId(base, ip)
  expect(bound).not.toEqual(base)
  expect(validId(bound, '2606:4700:4700::2')).toBe(true)
  expect(validId(bound, '2606:4700:4701::2')).toBe(false)
  for (const n of [1, 2, 3, 4]) {
    table.add({ host: '::1', port: 6881, id: Buffer.alloc(20, n) })
  }
  table.rebind(ip)
  expect(table.idFor('::1')).toEqual(bound)
  expect(table.idFor('127.0.0.1')).toEqual(base)
  for (const node of table.toArray()) expect(table.get(node.id, '::1')).toBe(node)
  expect(table.count()).toBeGreaterThan(0)
})

test('votes require independent public networks, a recent majority and matching families', () => {
  vi.useFakeTimers()
  onTestFinished(() => {
    vi.useRealTimers()
  })
  const votes = new AddressVotes()
  const ip = '8.8.8.8'
  for (const host of ['127.0.0.1', '10.1.1.1', '2606:4700::1', '1.1.1.1', '1.1.1.2', '2.2.2.2'])
    expect(votes.record(host, ip)).toBe(false)
  vi.advanceTimersByTime(600000)
  expect(votes.record('3.3.3.3', ip)).toBe(false)
  for (const host of ['4.4.4.4', '5.5.5.5', '6.6.6.6']) votes.record(host, '9.9.9.9')
  votes.record('1.1.1.1', ip)
  expect(votes.record('2.2.2.2', ip)).toBe(false)
  expect(votes.record('4.4.4.5', ip)).toBe(true)
  const v6 = new AddressVotes()
  for (const host of ['2606:4700:1::1', '2606:4700:1:2::1', '2606:4700:2::1'])
    expect(v6.record(host, '2606:4700::1')).toBe(false)
  expect(v6.record('2606:4700:3::1', '2606:4700::1')).toBe(true)
})

function transport() {
  const packets: KRpcMessage[] = []
  const socket = Object.assign(new EventEmitter(), {
    send(data: Uint8Array): void {
      packets.push(decodeMessage(Buffer.from(data), 20))
    },
    close(cb?: () => void): void {
      cb?.()
    },
  })
  const rpc = new Rpc({
    socket: socket as unknown as Socket,
    bootstrap: false,
    id: Buffer.alloc(20, 7),
  })
  const dht = new DHT({ krpc: rpc, bootstrap: false })
  onTestFinished(() => dht.destroy())
  const receive = (address: string, message: object, port = 6881): void => {
    socket.emit('message', Buffer.from(bencode.encode(message)), { address, port })
  }
  return { rpc, dht, packets, receive }
}

test('only matched replies and errors change the ID sent on queries and replies', () => {
  const { rpc, dht, packets, receive } = transport()
  const ip = encodePeer('8.8.8.8', 50000)
  const base = Buffer.from(dht.nodeId)
  for (const host of ['1.1.1.1', '2.2.2.2', '3.3.3.3']) {
    rpc.query({ host, port: 6881 }, { q: 'ping' }, () => {})
    const { t, a } = packets.pop()!
    expect(a?.id).toEqual(base)
    const reply =
      host === '3.3.3.3'
        ? { t, y: 'e', e: [203, 'invalid id'], ip }
        : { t, y: 'r', r: { id: bindId(Buffer.alloc(20, 1), host) }, ip }
    receive(host, reply, 9999)
    expect(dht.nodeIdFor(host)).toEqual(base)
    receive(host, reply)
  }
  const bound = bindId(base, '8.8.8.8')
  expect(dht.nodeIdFor('1.1.1.1')).toEqual(bound)
  expect(dht.nodeIdFor('::1')).toEqual(base)
  expect(dht.nodeId).toEqual(base)
  receive('1.1.1.1', { y: 'q', q: 'ping', t: 'ab', a: { id: Buffer.alloc(20) } })
  expect(packets.pop()).toMatchObject({ ip: encodePeer('1.1.1.1', 6881), r: { id: bound } })
  rpc.query({ host: '1.1.1.1', port: 6881 }, { q: 'ping' }, () => {})
  expect(packets.pop()?.a?.id).toEqual(bound)
})

test('legacy nodes can supply peers but cannot receive announces or displace valid contacts', async () => {
  const { dht, packets, receive } = transport()
  const host = '1.1.1.1'
  const id = Buffer.alloc(20, 1)
  const hash = Buffer.alloc(20, 2)
  expect(validId(id, host)).toBe(false)
  dht.addNode({ host, id, port: 6881 })
  const peer = vi.fn()
  dht.on('peer', peer)
  const result = new Promise<Error | null | undefined>((resolve) =>
    dht.announce(hash, 6881, resolve)
  )
  const t = packets.pop()!.t
  receive(host, { t, y: 'r', r: { id, token: 'ok', values: [encodePeer('5.6.7.8', 1234)] } })
  expect(await result).toBeInstanceOf(Error)
  expect(peer).toHaveBeenCalledOnce()
  expect(packets).toHaveLength(0)
  const valid = bindId(id, host)
  dht.addNode({ id: valid, host, port: 6881 })
  expect(dht.nodes.closest(id, 1)[0]?.id).toEqual(valid)
})

test.each(['put', 'announce_peer'])(
  'only matching IDs receive %s in a mixed lookup',
  async (method) => {
    const { dht, packets, receive } = transport()
    const legacy = { host: '2.2.2.2', port: 6881, id: Buffer.alloc(20, 2) }
    const good = { host: '1.1.1.1', port: 6881, id: bindId(Buffer.alloc(20, 1), '1.1.1.1') }
    dht.addNode(legacy)
    dht.addNode(good)
    const result = new Promise<void>((resolve, reject) => {
      const done = (err?: Error | null): void => (err ? reject(err) : resolve())
      if (method === 'put') dht.put({ v: Buffer.of(1) }, done)
      else dht.announce(Buffer.alloc(20), 6881, done)
    })
    for (const node of [good, legacy]) {
      const { t } = packets.shift()!
      receive(node.host, { t, y: 'r', r: { id: node.id, token: node.host } })
    }
    await Promise.resolve()
    expect(packets).toHaveLength(1)
    const write = packets.pop()!
    expect(write.q).toBe(method)
    expect(write.a?.token?.toString()).toBe(good.host)
    receive(good.host, { t: write.t, y: 'r', r: { id: good.id } })
    await result
  }
)
