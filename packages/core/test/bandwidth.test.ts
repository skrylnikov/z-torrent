import { setImmediate } from 'node:timers/promises'

import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { ThrottleGroup, throughput } from '../src/lib/bandwidth.js'

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['performance', 'setTimeout', 'clearTimeout'] })
})
afterEach(() => {
  vi.useRealTimers()
})

test('speed uses a five second window and drops stale samples after idle time', () => {
  const speed = throughput()
  expect(speed(100)).toBe(100)
  vi.advanceTimersByTime(1000)
  speed(50)
  vi.advanceTimersByTime(3900)
  expect(speed()).toBe(30)
  vi.advanceTimersByTime(100)
  expect(speed()).toBe(10)
  vi.advanceTimersByTime(6553600)
  expect(speed(25)).toBe(5)
})

test('peers share one byte budget and resume in order when the limit is removed', async () => {
  const group = new ThrottleGroup(200)
  const data = Uint8Array.from({ length: 240 }, (_, i) => i)
  const received: number[][] = [[], []]
  for (const bytes of received) {
    const stream = group.throttle()
    stream.on('data', (chunk: unknown) => {
      if (chunk instanceof Uint8Array) bytes.push(...chunk)
    })
    stream.write(data)
  }
  await setImmediate()
  await vi.advanceTimersByTimeAsync(1000)
  expect(received.map((bytes) => bytes.length)).toEqual([100, 100])
  group.setLimit(0)
  await vi.advanceTimersByTimeAsync(3000)
  expect(received.map((bytes) => bytes.length)).toEqual([100, 100])
  expect(vi.getTimerCount()).toBe(0)
  group.setLimit(400)
  await vi.advanceTimersByTimeAsync(500)
  expect(received.map((bytes) => bytes.length)).toEqual([200, 200])
  group.setLimit(-1)
  await setImmediate()
  for (const bytes of received) expect(Uint8Array.from(bytes)).toEqual(data)
  group.destroy()
  expect(vi.getTimerCount()).toBe(0)
})

test('idle time before the first write cannot fund a burst', async () => {
  const group = new ThrottleGroup(1000)
  const stream = group.throttle()
  let bytes = 0
  stream.on('data', (chunk: unknown) => {
    if (chunk instanceof Uint8Array) bytes += chunk.length
  })
  vi.advanceTimersByTime(3000)
  stream.write(new Uint8Array(1500))
  await setImmediate()
  expect(bytes).toBe(0)
  await vi.advanceTimersByTimeAsync(1000)
  expect(bytes).toBe(1000)
  group.destroy()
})

test('destroying a paused group releases pending writes without sending data', async () => {
  const group = new ThrottleGroup(0)
  const stream = group.throttle()
  const data = vi.fn()
  stream.on('data', data)
  stream.write(Uint8Array.of(42))
  await setImmediate()
  const closed = new Promise<void>((resolve) => stream.once('close', resolve))
  group.destroy()
  await closed
  expect(data).not.toHaveBeenCalled()
  expect(vi.getTimerCount()).toBe(0)
})

test('low limits rotate between peers and closing the last one cancels its timer', async () => {
  const group = new ThrottleGroup(1)
  const first = group.throttle()
  const second = group.throttle()
  const data = vi.fn()
  for (const stream of [first, second]) stream.on('data', data)
  first.write(Uint8Array.of(1, 2))
  second.write(Uint8Array.of(3, 4))
  await setImmediate()
  expect(group.setLimit(-2)).toBe(false)
  expect(group.setLimit(Infinity)).toBe(false)
  await vi.advanceTimersByTimeAsync(2000)
  expect(data.mock.calls).toEqual([[Uint8Array.of(1)], [Uint8Array.of(3)]])
  first.destroy()
  second.destroy()
  expect(vi.getTimerCount()).toBe(0)
})
