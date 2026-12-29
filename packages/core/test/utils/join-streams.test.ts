import { expect, test, vi } from 'vitest'

import { joinStreams } from '../../src/utils/join-streams.js'

test('streams open lazily and preserve byte order across file boundaries', async () => {
  const first = Uint8Array.of(1)
  const second = Uint8Array.of(2)
  const open = vi.fn(async function* (): AsyncGenerator<Uint8Array> {
    yield second
  })
  const stream = joinStreams([[first], open])
  expect((await stream.next()).value).toBe(first)
  expect(open).not.toHaveBeenCalled()
  expect((await stream.next()).value).toBe(second)
  expect((await stream.next()).done).toBe(true)
})
