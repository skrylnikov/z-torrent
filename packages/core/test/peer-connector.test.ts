import { EventEmitter } from 'node:events'

import { afterEach, expect, test, vi } from 'vitest'

import { PeerConnector } from '../src/lib/peer-connector.js'
import { Peer, type PeerSwarm } from '../src/lib/peer.js'
import type { ZTorrentClient } from '../src/lib/torrent-types.js'
import { TransportRoute } from '../src/lib/transport-route.js'
import Wire from '../src/protocol/index.js'

afterEach(() => {
  vi.restoreAllMocks()
  vi.useRealTimers()
})

function setup() {
  vi.useFakeTimers()
  const sockets: Socket[] = []
  class Socket extends EventEmitter {
    destroy = vi.fn()
    peer?: Peer
    handshake(hash = 'hash'): Peer {
      if (!this.peer) this.emit('connect')
      this.peer!.onHandshake(hash, 'remote')
      return this.peer!
    }
  }
  vi.spyOn(Peer.prototype, 'onConnect').mockImplementation(function (this: Peer) {
    if (this.destroyed) return
    const socket = this.conn as unknown as Socket
    socket.peer = this
    this.connected = true
    this.sentHandshake = true
    this.wire = new Wire(this.type, 0, false)
    clearTimeout(this.connectTimeout!)
    this.startHandshakeTimeout()
  })
  const connectPeer = vi.fn((_target: unknown, _type: 'tcp' | 'utp'): Socket => {
    const socket = new Socket()
    sockets.push(socket)
    return socket
  })
  const client = { platform: { connectPeer }, utp: true } as unknown as ZTorrentClient
  const swarm = {
    client,
    infoHash: 'hash',
    wires: [],
    handleWire: vi.fn(),
    removePeer: vi.fn(),
  } as unknown as PeerSwarm
  const addPeer = vi.fn()
  const register = vi.fn()
  const connector = new PeerConnector(client, addPeer, vi.fn(), register)
  const dial = (): Peer => {
    const peer = Peer.createUTPOutgoingPeer(
      '127.0.0.1:1234',
      swarm,
      client.throttleGroups,
      'manual'
    )
    connector.enqueue(peer)
    connector.drain(1)
    return peer
  }
  const types = (): unknown[] => connectPeer.mock.calls.map((call) => call[1])
  return { dial, connector, register, sockets, types, addPeer, client, connectPeer }
}

test('race ends only after a valid handshake and learns the winning route', () => {
  const { dial, connector, register, sockets, types, addPeer } = setup()
  dial()
  sockets[0]!.emit('connect')
  vi.advanceTimersByTime(249)
  expect(types()).toEqual(['tcp'])
  vi.advanceTimersByTime(1)
  expect(types()).toEqual(['tcp', 'utp'])
  expect(connector.pending).toBe(1)
  const winner = sockets[1]!.handshake()
  expect(sockets[0]!.destroy).toHaveBeenCalledOnce()
  sockets[0]!.emit('close')
  expect(register).toHaveBeenCalledExactlyOnceWith(winner)
  expect(connector.pending).toBe(0)
  winner.destroy()
  vi.advanceTimersByTime(1000)
  expect(addPeer).toHaveBeenCalledOnce()
  dial()
  vi.advanceTimersByTime(99)
  expect(types()).toEqual(['tcp', 'utp', 'utp'])
  vi.advanceTimersByTime(1)
  expect(types().at(-1)).toBe('tcp')
  connector.reset()
  vi.advanceTimersByTime(600000)
  dial()
  expect(types().at(-1)).toBe('tcp')
})

test('invalid handshake immediately starts the alternate and both failures retry once', () => {
  const { dial, sockets, types, register, addPeer } = setup()
  dial()
  sockets[0]!.handshake('wrong')
  expect(types()).toEqual(['tcp', 'utp'])
  sockets[1]!.emit('error', new Error('failed'))
  sockets[1]!.emit('close')
  vi.advanceTimersByTime(2000)
  expect(register).not.toHaveBeenCalled()
  expect(addPeer).toHaveBeenCalledOnce()
})

test('reset cancels the old tracker attempts and ignores late connections', () => {
  const { dial, connector, connectPeer, client, sockets, register, addPeer } = setup()
  dial()
  dial()
  expect(connectPeer).toHaveBeenCalledOnce()
  expect(connectPeer.mock.contexts[0]).toBe(client.platform)
  connector.reset()
  dial()
  sockets[0]!.emit('connect')
  sockets[0]!.emit('close')
  sockets[1]!.handshake()
  vi.advanceTimersByTime(15000)
  expect(connectPeer).toHaveBeenCalledTimes(2)
  expect(register).toHaveBeenCalledOnce()
  expect(addPeer).not.toHaveBeenCalled()
})

test.each([true, false])('probe stalled peer, original recovers = %s', (recovered) => {
  const { dial, connector, sockets, register } = setup()
  dial()
  const original = sockets[0]!.handshake()
  original.wire!.peerChoking = false
  original.wire!.request(0, 0, 16384)
  for (let i = 0; i < 2; i++) {
    vi.advanceTimersByTime(3000)
    connector.review(performance.now(), new Map())
  }
  expect(original.destroyed).toBe(false)
  if (recovered) original.wire!.downloaded++
  const alternate = sockets[1]!.handshake()
  expect(alternate.destroyed).toBe(recovered)
  expect(original.destroyed).toBe(!recovered)
  expect(register).toHaveBeenCalledTimes(recovered ? 1 : 2)
})

test('transfer speed and failures affect route cost', () => {
  const route = new TransportRoute()
  route.success('tcp', 50)
  route.success('utp', 100)
  expect(route.preference()).toBe('tcp')
  route.sample('tcp', 150000, false)
  route.sample('utp', 1000000, false)
  expect(route.preference()).toBe('utp')
  route.utp.failures++
  expect(route.preference()).toBe('tcp')
})

test('a rate limit suppresses probes and a failed probe respects the cooldown', () => {
  const { client, dial, connector, sockets, types } = setup()
  dial()
  const original = sockets[0]!.handshake()
  original.wire!.peerChoking = false
  original.wire!.request(0, 0, 16384)
  const review = (): void => {
    vi.advanceTimersByTime(3000)
    connector.review(performance.now(), new Map())
  }
  client.downloadLimit = 1024
  review()
  review()
  expect(types()).toEqual(['tcp'])
  client.downloadLimit = -1
  review()
  review()
  sockets[1]!.emit('close')
  review()
  review()
  expect(types()).toEqual(['tcp', 'utp'])
  expect(original.destroyed).toBe(false)
})

test('removing a pending peer cancels both sockets and their retry', () => {
  const { dial, connector, sockets, addPeer } = setup()
  const peer = dial()
  vi.advanceTimersByTime(250)
  connector.remove(peer)
  vi.advanceTimersByTime(15000)
  expect(connector.pending).toBe(0)
  expect(sockets).toHaveLength(2)
  for (const socket of sockets) expect(socket.destroy).toHaveBeenCalledOnce()
  expect(addPeer).not.toHaveBeenCalled()
})
