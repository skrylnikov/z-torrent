import { expect, test } from 'vitest'

import { RequestScheduler } from '../src/lib/request-scheduler.js'
import { Selections } from '../src/selections.js'

const source = { pieceLength: 16384, maxWebConns: 1, bitfield: { get: (): boolean => false } }
const peer = { peerPieces: { get: (): boolean => true } }

test('a peer missing the first stream piece does not advance the cursor for other peers', () => {
  const ranges = new Selections()
  ranges.insert({ from: 4, to: 6, offset: 0 })
  ranges.insert({ from: 0, to: 2, offset: 0, isStreamSelection: true })
  const requests: number[] = []
  const scheduler = new RequestScheduler((_, piece) => {
    requests.push(piece)
    return true
  })
  scheduler.schedule({ peerPieces: { get: (piece: number): boolean => piece > 0 } }, ranges, source)
  scheduler.schedule(peer, ranges, source)
  scheduler.schedule({ ...peer, peerChoking: true, peerAllowedFastSet: [4, 6] }, ranges, source)
  expect(requests).toEqual([1, 0, 6])
})

test('reset retries exhausted selections and respects the web seed pipeline limit', () => {
  const ranges = new Selections()
  ranges.insert({ from: 0, to: 0, offset: 0 })
  let available = false
  const scheduler = new RequestScheduler(() => available)
  expect(scheduler.schedule(peer, ranges, source)).toBe(false)
  available = true
  expect(scheduler.schedule(peer, ranges, source)).toBe(false)
  scheduler.reset()
  expect(scheduler.schedule({ ...peer, type: 'webSeed', requests: [0] }, ranges, source)).toBe(
    false
  )
  expect(scheduler.schedule(peer, ranges, source)).toBe(true)
})

test('respects peer reqq, startup floor and maximum request depth', () => {
  const scheduler = new RequestScheduler(() => true)
  const ranges = new Selections()
  ranges.insert({ from: 0, to: 10, offset: 0 })
  function allowed(length: number, speed: number, reqq?: number): boolean {
    return scheduler.schedule(
      {
        ...peer,
        requests: { length },
        downloadSpeed: () => speed,
        peerExtendedHandshake: { reqq },
      },
      ranges,
      source
    )
  }
  expect(allowed(3, 0)).toBe(true)
  expect(allowed(4, 0)).toBe(false)
  expect(allowed(2, 1e9, 2)).toBe(false)
  expect(allowed(127, 1e9)).toBe(true)
  expect(allowed(128, 1e9)).toBe(false)
})

test('near ranges of every reader precede minute prefetch', () => {
  const ranges = new Selections()
  ranges.insert({ from: 20, to: 40, offset: 0, isStreamSelection: true, priority: 1 })
  ranges.insert({ from: 80, to: 90, offset: 0, isStreamSelection: true, priority: 2 })
  const requested: number[] = []
  const scheduler = new RequestScheduler((_, index) => {
    requested.push(index)
    return true
  })
  scheduler.schedule(peer, ranges, source)
  expect(requested).toEqual([80])
})

test('playback queue limits audio prefetch and fills the first video piece within reqq', () => {
  const ranges = new Selections()
  ranges.insert({ from: 0, to: 10, offset: 0, isStreamSelection: true })
  const scheduler = new RequestScheduler(() => true)
  const torrent = { ...source, pieceLength: 256 * 1024 }
  function allowed(length: number, rate: number, speed = 0, reqq = 128): boolean {
    return scheduler.schedule(
      {
        ...peer,
        requests: { length },
        downloadSpeed: () => speed,
        peerExtendedHandshake: { reqq },
      },
      ranges,
      torrent,
      rate
    )
  }
  expect(allowed(1, 20000, 40000)).toBe(true)
  expect(allowed(2, 20000, 40000)).toBe(false)
  expect(allowed(15, 6000000)).toBe(true)
  expect(allowed(16, 6000000)).toBe(false)
  expect(allowed(3, 6000000, 0, 3)).toBe(false)
  expect(allowed(30, 750000, 1500000)).toBe(false)
})
