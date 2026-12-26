import { EventEmitter } from 'node:events'

import { expect, test, vi } from 'vitest'

import { PeerConnector } from '../src/lib/peer-connector.js'
import { Peer } from '../src/lib/peer.js'
import type { ZTorrentClient } from '../src/lib/torrent-types.js'

test('reset frees pending slots and ignores late connections from the old tracker', (): void => {
  const old = new EventEmitter()
  const current = new EventEmitter()
  const connectPeer = vi.fn().mockReturnValueOnce(old).mockReturnValueOnce(current)
  const client = { platform: { connectPeer }, utp: true } as unknown as ZTorrentClient
  const addPeer = vi.fn()
  const connector = new PeerConnector(client, addPeer, vi.fn())
  const peer = () => ({
    addr: '127.0.0.1:1234',
    type: Peer.TYPE_UTP_OUTGOING,
    startConnectTimeout: vi.fn(),
    destroy: vi.fn(),
    onConnect: vi.fn(),
  })
  const first = peer()
  connector.enqueue(first as unknown as Peer)
  connector.drain(1)
  connector.enqueue(peer() as unknown as Peer)
  connector.drain(1)
  expect(connectPeer).toHaveBeenCalledTimes(1)
  expect(connectPeer.mock.contexts[0]).toBe(client.platform)

  connector.reset()
  const second = peer()
  connector.enqueue(second as unknown as Peer)
  connector.drain(1)
  old.emit('connect')
  old.emit('close')
  current.emit('close')
  expect(first.onConnect).not.toHaveBeenCalled()
  expect(second.destroy).toHaveBeenCalled()
  expect(addPeer).toHaveBeenCalledTimes(1)
  expect(addPeer).toHaveBeenCalledWith(second.addr, 'tcp', undefined, undefined)
})
