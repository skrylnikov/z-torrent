import { expect, test } from 'vitest'

import { BitField } from '@z-torrent/core/protocol'

test('bitfield writes MSB first, including across byte boundaries', () => {
  const data = Uint8Array.of(0x80, 0)
  const bits = new BitField(data)
  bits.setAll([true, true, true], 7)
  expect(data).toEqual(Uint8Array.of(0x81, 0xc0))
  const selected: number[] = []
  bits.forEach((value, i) => {
    if (value) selected.push(i)
  }, 1)
  expect(selected).toEqual([7, 8, 9])
  bits.set(16)
  expect(bits.length).toBe(16)
})

test('peer bitfields grow only up to the configured capacity', () => {
  const bits = new BitField(0, { grow: 24 })
  bits.set(0xffffffff)
  bits.set(14, false)
  expect(bits.length).toBe(0)
  bits.set(0)
  bits.set(23)
  bits.set(24)
  expect(bits.buffer).toEqual(Uint8Array.of(128, 0, 1))
  bits.set(0, false)
  bits.set(23, false)
  expect(bits.isEmpty()).toBe(true)
})
