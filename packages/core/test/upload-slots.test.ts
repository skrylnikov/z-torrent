import { expect, test, vi } from 'vitest'

import { UploadSlots } from '../src/lib/upload-slots.js'

function peer(speed: number) {
  return {
    downloadSpeed: (): number => speed,
    peerInterested: true,
    choke: vi.fn(),
    unchoke: vi.fn(),
  }
}

test('disabled uploads choke every peer', () => {
  const wire = peer(10)
  new UploadSlots(0).update([wire])
  expect(wire.choke).toHaveBeenCalledOnce()
  expect(wire.unchoke).not.toHaveBeenCalled()
})

test('prioritizes the fastest peer and retains the optimistic slot for two more rounds', () => {
  const slots = new UploadSlots(2)
  const fast = peer(100)
  const slow = peer(1)
  slots.update([slow, fast])
  expect(fast.unchoke).toHaveBeenCalledOnce()
  expect(slow.unchoke).toHaveBeenCalledOnce()
  const newcomer = peer(5)
  slow.peerInterested = false
  for (let i = 0; i < 2; i++) slots.update([slow, fast, newcomer])
  expect(newcomer.choke).toHaveBeenCalledTimes(2)
  expect(slow.choke).not.toHaveBeenCalled()
  slots.update([slow, fast, newcomer])
  expect(newcomer.unchoke).toHaveBeenCalledOnce()
  expect(slow.choke).toHaveBeenCalledOnce()
})
