import { EventEmitter } from 'eventemitter3'
import { test, expect, vi } from 'vitest'

import { Peer } from '../src/lib/peer.js'
import Wire from '../src/protocol/index.js'
import { torrentFixtures } from './parse/fixtures/index.js'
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

test.each([false, true])(
  'startup checks existing pieces only when present (%s)',
  async (present) => {
    const client = new ZTorrentCore({ platform: minimalPlatform() })
    const store = Object.assign(new MinimalChunkStore(16384, {}), {
      hasStoredChunks: async (): Promise<boolean> => present,
    })
    const read = vi.spyOn(store, 'get')
    try {
      const torrent = client.add(torrentFixtures.leaves.torrent, { preloadedStore: store })
      await new Promise<void>((resolve) => torrent.once('ready', resolve))
      expect(torrent.pieces.length).toBeGreaterThan(0)
      expect(read).toHaveBeenCalledTimes(present ? torrent.pieces.length : 0)
      expect(torrent.bitfield!.isEmpty()).toBe(true)
      expect(torrent.done).toBe(false)
    } finally {
      client.destroy()
    }
  }
)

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

test('BEP 40 admits a better incoming peer only when the existing slot is idle', async () => {
  const discovery = Object.assign(new EventEmitter(), { destroy() {}, complete() {} })
  const client = new ZTorrentCore({
    platform: { ...minimalPlatform(), createDiscovery: () => discovery },
    maxConns: 1,
    sessionPeerLimit: 1,
    torrentPort: 6881,
  })
  const torrent = client.add(torrentFixtures.leaves.torrent, { skipVerify: true })
  async function incoming(host: string): Promise<Wire> {
    const peer = new Peer(host + ':6881', 'tcpIncoming')
    peer.swarm = torrent
    peer.connected = true
    const wire = new Wire(peer.type)
    peer.wire = wire
    wire.once('finish', () => peer.destroy())
    torrent.acceptIncomingPeer(peer)
    torrent.handleWire(wire, peer.id)
    await new Promise<void>((resolve) => setImmediate(resolve))
    return wire
  }
  try {
    await new Promise<void>((resolve) => torrent.once('ready', resolve))
    const low = await incoming('123.213.32.234')
    expect((await incoming('98.76.54.32')).destroyed).toBe(true)
    discovery.emit('trackerAnnounce', '123.213.32.10')
    const busy = vi.spyOn(low, 'downloadSpeed').mockReturnValue(32000)
    expect((await incoming('98.76.54.32')).destroyed).toBe(true)
    busy.mockRestore()
    // A second handshake while a rejected peer is closing cannot free two slots.
    const rejected = incoming('123.213.32.11')
    const competing = incoming('98.76.54.32')
    expect((await rejected).destroyed).toBe(true)
    expect((await competing).destroyed).toBe(true)
    expect(low.destroyed).toBe(false)
    const high = await incoming('98.76.54.32')
    expect(low.destroyed).toBe(true)
    expect(high.destroyed).toBe(false)
    expect((await incoming('123.213.32.234')).destroyed).toBe(true)
    expect(torrent.wires).toEqual([high])
  } finally {
    await new Promise<void>((resolve) => client.destroy(resolve))
  }
})

test.each([true, false])('BEP 34 respects torrent privacy (private = %s)', async (isPrivate) => {
  const platform = minimalPlatform()
  const discovery = vi.spyOn(platform, 'createDiscovery')
  const client = new ZTorrentCore({ platform, tracker: { dnsPreferences: true } })
  try {
    await new Promise<void>((resolve) => {
      client.add(torrentFixtures.leaves.torrent, { private: isPrivate, skipVerify: true }, () =>
        resolve()
      )
    })
    expect(discovery.mock.calls[0]?.[0].tracker).toMatchObject({ dnsPreferences: !isPrivate })
  } finally {
    await new Promise<void>((resolve) => client.destroy(resolve))
  }
})
