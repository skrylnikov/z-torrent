import { expect, test } from 'vitest'

import { PeerPriority } from '../src/lib/peer-priority.js'

test.each([
  ['123.213.32.10', '98.76.54.32', 0xec2d7224],
  ['123.213.32.10', '123.213.32.234', 0x99568189],
  ['123.213.32.10', '123.213.35.255', 0xf4f2b334],
  ['123.213.32.10', '123.213.32.10', 0x0cefc2cd],
  ['2606:4700:abcd:abff::ffff', '2606:4700:abcd:cdff::ffff', 0x8b1180ba],
] as const)('BEP 40 symmetric priority for %s and %s', (a, b, expected) => {
  const first = new PeerPriority()
  const second = new PeerPriority()
  first.bind(a, 1)
  second.bind(b, 257)
  expect(first.rank(b, 257)).toBe(expected)
  expect(second.rank(a, 1)).toBe(expected)
})

test('public listener wins over tracker hints and hints stay local to the torrent and family', () => {
  const first = new PeerPriority()
  const second = new PeerPriority()
  first.bind('123.213.32.10', 6881)
  first.observe('1.2.3.4')
  second.bind('::', 6881)
  expect(second.rank('98.76.54.32', 1234)).toBeUndefined()
  second.observe('123.213.32.10')
  second.observe('10.0.0.1')
  for (const priority of [first, second]) {
    expect(priority.rank('::ffff:98.76.54.32', 1234)).toBe(0xec2d7224)
    for (const host of ['::1', '2606:4700::1234', 'invalid', '127.0.0.1', '192.168.1.1']) {
      expect(priority.rank(host, 1234)).toBeUndefined()
    }
  }
})
