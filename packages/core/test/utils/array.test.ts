import { expect, test, vi } from 'vitest'

import { arrayRemove, randomOrder } from '../../src/utils/array.js'

test('unordered removal moves the last item and ignores missing positions', () => {
  const values = [1, 2, 3, 4]
  arrayRemove(values, 1)
  expect(values).toEqual([1, 4, 3])
  arrayRemove(values, -1)
  arrayRemove(values, values.length)
  arrayRemove(values, 2)
  expect(values).toEqual([1, 4])
})

test('random order swaps only on demand and visits each item once', () => {
  const random = vi.spyOn(Math, 'random').mockReturnValue(0.9)
  try {
    const values = [1, 2, 3]
    const order = randomOrder(values)
    expect(order.next().value).toBe(3)
    expect(values).toEqual([3, 2, 1])
    expect([...order]).toEqual([1, 2])
  } finally {
    random.mockRestore()
  }
})
