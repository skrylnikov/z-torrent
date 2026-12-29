import { createSocket } from 'node:dgram'

import bencode from 'bencode'
import { expect, onTestFinished, test, vi } from 'vitest'

import { decodeMessage } from '../../src/dht/codec.js'
import { Rpc } from '../../src/dht/rpc.js'

const host = '127.0.0.1'

async function listen(): Promise<Rpc> {
  const rpc = new Rpc({ bootstrap: false })
  onTestFinished(() => new Promise<void>((resolve) => rpc.destroy(resolve)))
  await new Promise<void>((resolve) => rpc.bind(0, host, resolve))
  return rpc
}

test('timeout releases a slot and shutdown cancels both active and queued requests', async () => {
  const server = await listen()
  const node = { host, port: server.address().port }
  const client = new Rpc({ bootstrap: false, concurrency: 1, timeout: 250 })
  const ping = { q: 'ping' }
  const first = vi.fn()
  server.on('query', (query, peer) => {
    if (first.mock.calls.length) server.response(peer, query, {})
  })
  const cancelled = vi.fn()
  try {
    client.query(node, ping, first)
    await new Promise<void>((resolve, reject) => {
      client.query(node, ping, (err) => (err ? reject(err) : resolve()))
    })
    expect(first).toHaveBeenCalledOnce()
    expect(first.mock.calls[0]![0]).toMatchObject({ code: 'ETIMEDOUT' })
    client.query(node, ping, cancelled)
    client.query(node, ping, cancelled)
  } finally {
    await new Promise<void>((resolve) => client.destroy(resolve))
  }
  expect(cancelled).toHaveBeenCalledTimes(2)
  expect(cancelled.mock.calls.every(([err]) => err instanceof Error)).toBe(true)
})

test('ignores a reply from another port and follows compact contacts only once', async () => {
  const client = await listen()
  const seed = await listen()
  const other = await listen()
  const contact = { id: other.id, host, port: other.address().port }
  client.nodes.add({ id: seed.id, host, port: seed.address().port })
  seed.on('query', (query, peer) => {
    other.response(peer, query, {})
    seed.response(peer, query, {}, [contact, contact])
  })
  other.on('query', (query, peer) => other.response(peer, query, {}, [contact]))
  const ids: Buffer[] = []
  await new Promise<void>((resolve, reject) => {
    client.closest(
      client.id,
      { q: 'find_node', a: { target: client.id } },
      (message) => {
        ids.push(message.r!.id)
        return true
      },
      (err) => (err ? reject(err) : resolve())
    )
  })
  expect(ids).toEqual([seed.id, other.id])
})

test('rejects malformed bencode and preserves binary transaction IDs', async () => {
  for (const data of ['d1:t-2:xe', 'd1:t99:xe', 'd1:tl' + 'l'.repeat(20) + 'e'.repeat(22)]) {
    expect(() => decodeMessage(Buffer.from(data), 20)).toThrow()
  }
  const server = await listen()
  server.on('query', (query, peer) => server.response(peer, query, {}))
  const socket = createSocket('udp4')
  onTestFinished(() => {
    socket.close()
  })
  const t = Buffer.from([255, 0, 128])
  const reply = new Promise<Buffer>((resolve) => socket.once('message', resolve))
  socket.send(
    bencode.encode({ t, y: 'q', q: 'ping', a: { id: Buffer.alloc(20) } }),
    server.address().port,
    host
  )
  expect(decodeMessage(await reply, 20)).toEqual({ t, y: 'r', r: { id: server.id } })
})

test('BEP 43 queries get replies without entering the routing table', async () => {
  const full = await listen()
  const mobile = new Rpc({ bootstrap: false, readOnly: true })
  onTestFinished(() => new Promise<void>((resolve) => mobile.destroy(resolve)))
  await new Promise<void>((resolve) => mobile.bind(0, host, resolve))
  full.on('query', (message, peer) => {
    expect(message).toMatchObject({ ro: 1 })
    full.response(peer, message, {})
  })
  await new Promise<void>((resolve, reject) => {
    mobile.query({ host, port: full.address().port }, { q: 'ping' }, (error) =>
      error ? reject(error) : resolve()
    )
  })
  expect(full.nodes.get(mobile.id)).toBeNull()
  const incoming = vi.fn()
  mobile.on('query', incoming)
  full.query({ host, port: mobile.address().port }, { q: 'ping' }, () => {})
  await new Promise((resolve) => setTimeout(resolve, 50))
  expect(incoming).not.toHaveBeenCalled()
})
