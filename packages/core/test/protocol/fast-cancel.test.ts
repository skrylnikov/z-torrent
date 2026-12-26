import { once } from 'node:events'
import { setImmediate } from 'node:timers/promises'

import { expect, test, vi } from 'vitest'

import Wire from '@z-torrent/core/protocol'

test('Fast returns exactly one rejection when a request is cancelled during a read', async () => {
  const a = new Wire()
  const b = new Wire()
  try {
    a.pipe(b).pipe(a)
    const ready = once(a, 'unchoke')
    a.handshake(Buffer.alloc(20), Buffer.alloc(20, 1), { fast: true })
    b.handshake(Buffer.alloc(20), Buffer.alloc(20, 2), { fast: true })
    b.unchoke()
    await ready
    const request = new Promise<(err: Error | null, block: Uint8Array | null) => void>((resolve) =>
      b.once('request', (_index, _offset, _length, respond) => resolve(respond))
    )
    const reply = vi.fn()
    a.on('reject', reply)
    a.on('piece', reply)
    a.request(0, 0, 3, () => {})
    const respond = await request
    const rejected = once(a, 'reject')
    a.cancel(0, 0, 3)
    expect(await rejected).toEqual([0, 0, 3])
    respond(null, Buffer.from('123'))
    await setImmediate()
    expect(reply).toHaveBeenCalledTimes(1)
  } finally {
    a.destroy()
    b.destroy()
  }
})
