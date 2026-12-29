import { expect, test, vi } from 'vitest'

import { PeerCache } from '../../src/dht/peer-cache.js'

test('bound peers globally and expire each announcement from its last refresh', () => {
  vi.useFakeTimers()
  try {
    const cache = new PeerCache(2, 100)
    cache.add('a', Buffer.of(1))
    cache.add('b', Buffer.of(1))
    vi.advanceTimersByTime(50)
    cache.add('a', Buffer.of(1))
    cache.add('c', Buffer.of(2))
    expect(cache.get('b')).toEqual([])
    vi.advanceTimersByTime(50)
    expect(cache.get('a')).toEqual([Buffer.of(1)])
    vi.advanceTimersByTime(50)
    expect(cache.get('a')).toEqual([])
    expect(cache.get('c')).toEqual([])
  } finally {
    vi.useRealTimers()
  }
})

test('sample at most 100 unique peers per response', () => {
  const cache = new PeerCache(200, Infinity)
  for (let i = 0; i < 150; i++) cache.add('a', Buffer.of(i))
  expect(new Set(cache.get('a').map((peer) => peer[0])).size).toBe(100)
  cache.clear()
  expect(cache.get('a')).toEqual([])
})
