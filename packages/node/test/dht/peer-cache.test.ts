import { expect, test, vi } from 'vitest'

import { encodePeer } from '../../src/dht/codec.js'
import { PeerCache } from '../../src/dht/peer-cache.js'

const peer = (id: number): Buffer => encodePeer('192.0.2.' + id, 6881)

test('bound peers globally and expire each announcement from its last refresh', () => {
  vi.useFakeTimers()
  try {
    const cache = new PeerCache(2, 100)
    cache.add('a', peer(1))
    cache.add('b', peer(1))
    vi.advanceTimersByTime(50)
    cache.add('a', peer(1))
    cache.add('c', peer(2))
    expect(cache.get('b')).toEqual([])
    vi.advanceTimersByTime(50)
    expect(cache.get('a')).toEqual([peer(1)])
    vi.advanceTimersByTime(50)
    expect(cache.get('a')).toEqual([])
    expect(cache.get('c')).toEqual([])
  } finally {
    vi.useRealTimers()
  }
})

test('sample at most 100 unique peers per response', () => {
  const cache = new PeerCache(200, Infinity)
  for (let i = 0; i < 150; i++) cache.add('a', peer(i))
  expect(new Set(cache.get('a').map((addr) => addr[3])).size).toBe(100)
  cache.clear()
  expect(cache.get('a')).toEqual([])
})
