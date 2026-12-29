import { test, expect, vi } from 'vitest'
import { ZTorrentCore } from '../src/client.js'
import type { ChunkStore, PlatformAdapter } from '../src/interfaces.js'

class MinimalChunkStore implements ChunkStore {
  constructor(_pieceLength: number, _opts: Record<string, unknown>) {}
  get(
    _index: number,
    _opts: { offset?: number; length?: number },
    cb: (err: Error | null, chunk?: Uint8Array) => void
  ): void {
    cb(null, undefined)
  }
  put(_index: number, _chunk: Uint8Array, cb: (err?: Error) => void): void {
    cb()
  }
  close(cb: () => void): void {
    cb()
  }
}

function minimalPlatform(): PlatformAdapter {
  return {
    defaultStore: MinimalChunkStore,
    tmpDir: '/tmp',
    fsConcurrency: 1,
    utpSupport: false,
    idleCallback: null,
    createServer() {
      return { destroy: (cb: () => void) => cb() }
    },
    createDiscovery() {
      return {
        on() {},
        removeListener() {},
        destroy() {},
        complete() {},
      }
    },
  }
}

test('ZTorrentCore requires platform', () => {
  expect(() => new ZTorrentCore({} as never)).toThrow('platform adapter is required')
})

test('ZTorrentCore constructs with platform', () => {
  const client = new ZTorrentCore({ platform: minimalPlatform() })
  expect(client.peerId.length).toBeGreaterThan(0)
  expect(client.nodeId.length).toBeGreaterThan(0)
  expect(client.debugId.length).toBeGreaterThan(0)
  client.destroy()
})

test.each([
  [{}, true, true, false],
  [{ natUpnp: false }, false, true, false],
  [{ natPmp: false }, true, false, false],
  [{ natUpnp: 'permanent', natPmp: false }, true, false, true],
  [{ natUpnp: false, natPmp: false }, false, false, false],
] as const)(
  'NAT protocol selection with %j',
  async (opts, enableUPNP, enablePMP, upnpPermanentFallback) => {
    const destroy = vi.fn(async () => {})
    const createNatTraversal = vi.fn(() => ({ map: vi.fn(), destroy }))
    const client = new ZTorrentCore({
      ...opts,
      platform: { ...minimalPlatform(), createNatTraversal },
    })
    await new Promise<void>((resolve) => client.destroy(resolve))
    if (enableUPNP || enablePMP) {
      expect(createNatTraversal).toHaveBeenCalledExactlyOnceWith({
        enableUPNP,
        enablePMP,
        upnpPermanentFallback,
      })
      expect(destroy).toHaveBeenCalledOnce()
    } else {
      expect(createNatTraversal).not.toHaveBeenCalled()
    }
  }
)
