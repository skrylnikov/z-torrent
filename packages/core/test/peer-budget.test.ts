import { expect, test } from 'vitest'

import { PeerBudget, PeerPool, share, type PeerDemand } from '../src/lib/peer-budget.js'

function job(wanted: number, playback = false): PeerDemand {
  return { wanted, playback, slots: () => 0, review() {}, apply() {} }
}

test('probe rolls back on a plateau and waits before retrying', () => {
  const budget = new PeerBudget()
  budget.sample(500, 5000000, true, 200, 42, false)
  expect(budget.target).toBe(128)
  budget.sample(2500, 5200000, true, 200, 0, false)
  expect(budget.target).toBe(48)
  budget.sample(4000, 5000000, true, 200, 0, false)
  expect(budget.target).toBe(48)
  budget.sample(17500, 5000000, true, 200, 0, false)
  expect(budget.target).toBe(64)
})

test('retain a faster cohort when a trim loses throughput', () => {
  const budget = new PeerBudget()
  budget.sample(500, 5000000, true, 200, 42, false)
  budget.sample(2500, 10000000, true, 200, 0, false)
  expect(budget.target).toBe(96)
  budget.sample(4500, 8500000, true, 200, 0, false)
  expect(budget.target).toBe(128)
})

test('only full swarms with spare work and bandwidth grow', () => {
  const budget = new PeerBudget()
  budget.sample(500, 5000000, true, 200, 42, true)
  budget.sample(4000, 5000000, false, 200, 0, false)
  budget.sample(6000, 5000000, true, 48, 0, false)
  expect(budget.target).toBe(48)
})

test('session redistributes unused slots and prioritizes playback', () => {
  expect(share([job(30), job(30, true)], 12)).toEqual([4, 8])
  expect(share([job(30), job(2, true)], 12)).toEqual([10, 2])
  expect(share([job(2), job(2, true)], 1)).toEqual([0, 1])
  const pool = new PeerPool(4)
  const pending = job(5)
  pending.slots = () => 4
  pool.add(pending)
  expect(pool.free).toBe(0)
  pool.remove(pending)
  expect(pool.free).toBe(4)
  expect(() => new PeerPool(0)).toThrow(RangeError)
})
