import { expect, test } from 'vitest'

import { encodePeer } from '../../src/dht/codec.js'
import { PeerCache } from '../../src/dht/peer-cache.js'
import { ScrapeFilters } from '../../src/dht/scrape.js'

test('BEP 33 reference set counts all IPv4 and IPv6 addresses beyond the response sample', () => {
  const cache = new PeerCache(2000, 0)
  for (let i = 0; i < 256; i++) cache.add('a', encodePeer('192.0.2.' + i, 6881))
  for (let i = 0; i < 1000; i++) cache.add('a', encodePeer('2001:db8::' + i.toString(16), 6881))
  const { BFpe, BFsd } = cache.filters('a')!
  expect(BFpe.subarray(0, 4).toString('hex')).toBe('f6c3f5ea')
  const union = new ScrapeFilters()
  union.merge(BFsd, BFpe)
  union.merge(BFsd, BFpe)
  expect(union.result()).toEqual({ peers: 1225, seeds: 0, responses: 2 })
})

test('incomplete, malformed and saturated filters do not report an empty swarm', () => {
  const union = new ScrapeFilters()
  const empty = Buffer.alloc(256)
  union.merge()
  union.merge(empty)
  union.merge(Buffer.alloc(255), empty)
  union.merge(empty, Buffer.alloc(256, 255))
  expect(union.result()).toBeNull()
  union.merge(empty, empty)
  expect(union.result()).toEqual({ seeds: 0, peers: 0, responses: 1 })
})

test('noseed prioritizes downloaders, port and seed changes replace entries, eviction invalidates filters', () => {
  const cache = new PeerCache(2, 0)
  const seed = encodePeer('192.0.2.1', 6881)
  const peer = encodePeer('192.0.2.2', 6881)
  cache.add('a', seed, true)
  cache.add('a', peer)
  expect(cache.get('a', 6, true)).toEqual([peer, seed])
  const first = cache.filters('a')!
  const updated = encodePeer('192.0.2.2', 8000)
  cache.add('a', updated, true)
  expect(cache.get('a')).toHaveLength(2)
  expect(cache.get('a')).toContainEqual(updated)
  const next = cache.filters('a')!
  expect(next.BFpe).toEqual(Buffer.alloc(256))
  expect(next.BFsd).not.toEqual(first.BFsd)
  cache.add('b', peer)
  expect(cache.filters('a')!.BFsd).not.toEqual(next.BFsd)
  cache.clear()
  expect(cache.filters('a')).toBeUndefined()
})

test('a full swarm evicts the oldest IP and keeps refreshed addresses', () => {
  const cache = new PeerCache(10000, 0)
  const addr = (i: number): Buffer => encodePeer('2001:db8::' + i.toString(16), 6881)
  for (let i = 0; i < 6000; i++) cache.add('a', addr(i), i < 2)
  cache.add('a', addr(0), true)
  cache.add('a', addr(6000))
  const expected = new ScrapeFilters()
  expected.add(addr(0).subarray(0, -2), true)
  expect(cache.filters('a')!.BFsd).toEqual(expected.BFsd)
})
