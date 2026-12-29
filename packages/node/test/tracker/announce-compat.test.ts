import { EventEmitter } from 'node:events'

import bencode from 'bencode'
import { expect, test, vi } from 'vitest'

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

test('BEP 21 excludes partial seeds from downloaders across transitions', async () => {
  const { Swarm } = await import('../../src/tracker/server/swarm.js')
  const swarm = new Swarm('test', {})
  for (const [event, left, downloaders] of [
    ['paused', 4, 0],
    ['paused', 4, 0],
    ['update', 4, 1],
    ['paused', 4, 0],
    ['completed', 0, 0],
    ['update', Infinity, 0],
    ['paused', 4, 0],
    ['stopped', 4, 0],
  ] as const) {
    swarm.announce(
      { type: 'http', event, left, addr: '127.0.0.1:1', peer_id: 'p', numwant: 0 },
      (err) => expect(err).toBeNull()
    )
    swarm.scrape({}, (_, stats) =>
      expect(stats).toMatchObject({
        downloaders,
        ...(event === 'stopped' ? { downloaded: 1 } : {}),
        incomplete: event === 'stopped' || !left || !Number.isFinite(left) ? 0 : 1,
      })
    )
  }
})

test('BEP 24 external IP is taken from packed bytes only', () => {
  const client = new EventEmitter()
  const tracker = new HTTPTracker(client as never, 'http://tracker.invalid/announce')
  const observed: Array<string | undefined> = []
  client.on('update', (data: { externalIp?: string }) => observed.push(data.externalIp))
  for (const ip of [
    Buffer.from([8, 8, 4, 4]),
    Buffer.from('26064700470000000000000000001111', 'hex'),
    Buffer.from('8.8.8.8'),
  ]) {
    tracker._onAnnounceResponse({ 'external ip': ip, externalIp: 'spoofed' })
  }
  expect(observed).toEqual(['8.8.4.4', '2606:4700:4700::1111', undefined])
})

test('BEP 31 delays only the failed query and respects never on HTTP errors', async () => {
  const tracker = new HTTPTracker(new EventEmitter() as never, 'http://tracker.invalid/announce')
  const failure = (value: string | number, status: number): Response =>
    new Response(Buffer.from(bencode.encode({ 'failure reason': 'busy', 'retry in': value })), {
      status,
    })
  const fetch = vi
    .spyOn(globalThis, 'fetch')
    .mockResolvedValueOnce(failure('5', 200))
    .mockResolvedValueOnce(failure('never', 503))
    .mockResolvedValueOnce(failure(1, 200))
  const now = vi.spyOn(Date, 'now').mockReturnValue(0)
  try {
    await expect(tracker._request(tracker.announceUrl, {})).rejects.toThrow('busy')
    await expect(tracker._request(tracker.scrapeUrl!, {})).rejects.toThrow('503')
    now.mockReturnValue(299_999)
    await expect(tracker._request(tracker.announceUrl, { left: 1 })).rejects.toThrow('deferred')
    now.mockReturnValue(300_000)
    await expect(tracker._request(tracker.announceUrl, {})).rejects.toThrow('busy')
    await expect(tracker._request(tracker.announceUrl, {})).rejects.toThrow('deferred')
    await expect(tracker._request(tracker.scrapeUrl!, {})).rejects.toThrow('deferred')
    expect(fetch).toHaveBeenCalledTimes(3)
  } finally {
    now.mockRestore()
    fetch.mockRestore()
    tracker.destroy()
  }
})

test('IPv6 UDP ignores the IPv4 override and preserves the source address', () => {
  const packet = Buffer.alloc(98)
  packet.set(CONNECTION_ID)
  packet.writeUInt32BE(1, 8)
  packet.writeUInt32BE(0xc0000201, 84)
  packet.writeUInt16BE(6881, 96)
  expect(
    parseUdpRequest(packet, { address: '2001:db8::1', port: 2345, family: 'IPv6', size: 98 })
  ).toMatchObject({
    addr: '[2001:db8::1]:6881',
    ip: '2001:db8::1',
  })
})

test('BEP 21 preserves paused on start and update until selection resumes', async () => {
  const { Client } = await import('../../src/tracker/client.js')
  const announce = vi.spyOn(HTTPTracker.prototype, 'announce').mockImplementation(() => {})
  let partial = true
  const client = new Client({
    infoHash: 'a'.repeat(40),
    peerId: 'b'.repeat(40),
    port: 6881,
    announce: 'http://tracker.invalid/announce',
    getAnnounceOpts: () => ({ left: 123, ...(partial ? { event: 'paused' } : {}) }),
  })
  try {
    client.start()
    client.update()
    partial = false
    client.update()
    partial = true
    client.stop()
    expect(announce.mock.calls.map(([opts]) => opts.event)).toEqual([
      'paused',
      'paused',
      undefined,
      'stopped',
    ])
    expect(announce.mock.calls[0]?.[0].left).toBe(123)
  } finally {
    client.destroy()
    announce.mockRestore()
  }
})
