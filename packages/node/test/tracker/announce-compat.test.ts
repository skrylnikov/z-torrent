import { EventEmitter } from 'node:events'

import bencode from 'bencode'
import { expect, test } from 'vitest'

import { CONNECTION_ID } from '@z-torrent/core/tracker/common'

import { HTTPTracker } from '../../src/tracker/client/http-tracker.js'
import { urlDataOptions } from '../../src/tracker/client/udp-tracker.js'
import { parseUdpRequest } from '../../src/tracker/server/parse-udp.js'

test('UDP announce preserves large counters and explicit IPv4 address', () => {
  const packet = Buffer.alloc(98)
  packet.set(CONNECTION_ID)
  packet.writeUInt32BE(1, 8)
  packet.writeBigUInt64BE(2n ** 31n, 56)
  packet.writeBigUInt64BE(2n ** 32n, 64)
  packet.writeBigUInt64BE(2n ** 44n + 7n, 72)
  packet.writeUInt32BE(0xc0000201, 84)
  packet.writeUInt16BE(6881, 96)
  expect(
    parseUdpRequest(packet, { address: '127.0.0.1', port: 1234, family: 'IPv4', size: 98 })
  ).toMatchObject({
    downloaded: 2 ** 31,
    left: 2 ** 32,
    uploaded: 2 ** 44 + 7,
    addr: '192.0.2.1:6881',
  })
})

test('BEP 41 preserves encoded URLData across options and rejects truncated fields', () => {
  const url = new URL('udp://tracker.invalid:80/' + 'a'.repeat(254) + '?key=a%2Fb#ignored')
  const header = Buffer.alloc(98)
  header.set(CONNECTION_ID)
  header.writeUInt32BE(1, 8)
  const packet = Buffer.concat([header, Buffer.from([1, 8, 1, 9]), ...urlDataOptions(url)])
  const source = { address: '127.0.0.1', port: 1234, family: 'IPv4', size: packet.length } as const
  expect(packet.subarray(102, 104)).toEqual(Buffer.from([2, 255]))
  expect(parseUdpRequest(packet, source).urlData).toBe(url.pathname + url.search)
  expect(() => parseUdpRequest(packet.subarray(0, -1), source)).toThrow('Invalid UDP option')
  expect(
    parseUdpRequest(Buffer.concat([header, Buffer.from([0, 2])]), source).urlData
  ).toBeUndefined()
})

test('noncompact HTTP announces decode IP bytes for both families', () => {
  const client = new EventEmitter()
  const peers: string[] = []
  client.on('peer', (addr: string) => peers.push(addr))
  const tracker = new HTTPTracker(client as never, 'http://tracker.invalid/announce')
  const data = bencode.encode({
    peers: [{ ip: '192.0.2.1', port: 6881 }],
    peers6: [{ ip: '2001:db8::1', port: 6882 }],
  })
  tracker._onAnnounceResponse(
    bencode.decode(Buffer.from(data)) as Parameters<HTTPTracker['_onAnnounceResponse']>[0]
  )
  expect(peers).toEqual(['192.0.2.1:6881', '[2001:db8::1]:6882'])
})
