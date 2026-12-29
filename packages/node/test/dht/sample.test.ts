import { expect, onTestFinished, test, vi } from 'vitest'

import { DHT } from '../../src/dht/client.js'
import { encodePeer } from '../../src/dht/codec.js'
import { PeerCache } from '../../src/dht/peer-cache.js'
import { parseSample } from '../../src/dht/sample.js'

async function listen(readOnly = false): Promise<DHT> {
  const dht = new DHT({ readOnly, bootstrap: false, family: 'dual', timeout: 500 })
  onTestFinished(() => new Promise<void>((resolve) => dht.destroy(resolve)))
  await new Promise<void>((resolve) => dht.listen(0, resolve))
  return dht
}

test('BEP 51 samples one node, with separate IPv4 and IPv6 refresh windows', async () => {
  const server = await listen()
  const reader = await listen()
  const port = server.address().port
  const addr = '127.0.0.1:' + port
  const v6 = '[::1]:' + port
  const pending = reader.sampleInfohashes(addr)
  await expect(reader.sampleInfohashes(addr)).rejects.toThrow('pending')
  expect(await pending).toMatchObject({ num: 0, interval: 0, samples: [] })
  const publisher = await listen()
  publisher.addNode({ host: '127.0.0.1', port, id: server.nodeId })
  const hashes = Array.from({ length: 25 }, (_, i) => Buffer.alloc(20, i))
  for (const hash of hashes) {
    await new Promise<void>((resolve, reject) =>
      publisher.announce(hash, 6881, (err) => (err ? reject(err) : resolve()))
    )
  }
  for (const host of ['127.0.0.1', '::1']) {
    for (let i = 1; i <= 4; i++) server.addNode({ host, port: 6800 + i, id: Buffer.alloc(20, i) })
  }
  const sample = await reader.sampleInfohashes(addr, '00'.repeat(20))
  expect(sample).toMatchObject({ id: server.nodeId.toString('hex'), num: 25, interval: 300 })
  expect(new Set(sample!.samples).size).toBe(24)
  expect(hashes.map((hash) => hash.toString('hex'))).toEqual(
    expect.arrayContaining(sample!.samples)
  )
  expect(sample!.nodes.map((n) => n.addr)).toEqual(
    expect.arrayContaining(['127.0.0.1:6801', '[::1]:6801'])
  )
  await expect(reader.sampleInfohashes(addr)).rejects.toThrow('refresh')
  expect((await reader.sampleInfohashes(v6))?.samples).toEqual(sample!.samples)
  await expect(reader.sampleInfohashes('[0:0:0:0:0:0:0:1]:' + port)).rejects.toThrow('refresh')
  await expect(reader.sampleInfohashes(addr, 'ab')).rejects.toThrow('target')
  await expect(reader.sampleInfohashes('localhost:6881')).rejects.toThrow('endpoint')
})

test('read-only nodes stay silent and a timeout releases the pending request', async () => {
  const server = await listen(true)
  const reader = await listen()
  const addr = '127.0.0.1:' + server.address().port
  expect(await reader.sampleInfohashes(addr)).toBeNull()
  expect(await reader.sampleInfohashes(addr)).toBeNull()
})

test('BEP 51 distinguishes unsupported, empty and malformed responses', () => {
  const id = Buffer.alloc(20)
  expect(parseSample({ id }, false)).toBeNull()
  const empty = { id, interval: 21600, num: 0, samples: Buffer.alloc(0) }
  expect(parseSample(empty, false)?.samples).toEqual([])
  for (const fields of [
    { interval: 21601 },
    { interval: -1 },
    { num: -1 },
    { samples: id },
    { num: 1, samples: Buffer.alloc(19) },
    { nodes: Buffer.alloc(1) },
    { nodes6: Buffer.alloc(26) },
  ]) {
    expect(() => parseSample({ ...empty, ...fields }, false)).toThrow()
  }
})

test('cached BEP 51 samples exclude expired announcements and count distinct swarms', () => {
  const now = vi.spyOn(Date, 'now').mockReturnValue(100)
  onTestFinished(() => {
    now.mockRestore()
  })
  const cache = new PeerCache(100, 1000)
  for (let i = 0; i < 25; i++)
    cache.add(Buffer.alloc(20, i).toString('hex'), encodePeer('127.0.0.1', 6881))
  expect(cache.sample().samples).toHaveLength(480)
  now.mockReturnValue(700)
  const hash = Buffer.alloc(20, 1)
  for (const host of ['127.0.0.1', '::1']) cache.add(hash.toString('hex'), encodePeer(host, 6881))
  now.mockReturnValue(1200)
  expect(cache.sample()).toEqual({ num: 1, interval: 0, samples: hash })
})
