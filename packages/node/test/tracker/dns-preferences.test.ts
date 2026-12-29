import { Resolver } from 'node:dns/promises'

import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { Client } from '../../src/tracker/client.js'
import { trackerPreferences } from '../../src/tracker/client/dns-preferences.js'
import { HTTPTracker } from '../../src/tracker/client/http-tracker.js'
import { UDPTracker } from '../../src/tracker/client/udp-tracker.js'

const options = {
  announce: 'http://tracker.example/announce',
  infoHash: 'a'.repeat(40),
  peerId: 'b'.repeat(40),
  port: 6881,
}

beforeEach(() => {
  vi.stubEnv('NODE_USE_ENV_PROXY', '0')
})

afterEach(() => {
  vi.restoreAllMocks()
  vi.unstubAllEnvs()
})

test('BEP 34 joins TXT chunks, ignores unknown words and keeps listed endpoints', async () => {
  const txt = vi
    .spyOn(Resolver.prototype, 'resolveTxt')
    .mockResolvedValue([['unrelated'], ['BITTOR', 'RENT UDP:0 TCP:65536 OTHER UDP:1337 TCP:8080']])
  expect(
    await trackerPreferences([
      options.announce,
      'http://tracker.example:8080/announce',
      'udp://tracker.example:1337/announce',
      'https://tracker.example/announce',
      'http://tracker.example/secret/announce',
      'http://tracker.example/announce?passkey=secret',
      'http://user:pass@tracker.example/announce',
    ])
  ).toEqual([
    'udp://tracker.example:1337/announce',
    'http://tracker.example:8080/announce',
    'https://tracker.example:8080/announce',
  ])
  expect(txt).toHaveBeenCalledExactlyOnceWith('tracker.example')
})

test('BEP 34 distinguishes denial from missing or failed TXT and never downgrades HTTPS', async () => {
  vi.spyOn(Resolver.prototype, 'resolveTxt')
    .mockResolvedValueOnce([['BITTORRENT']])
    .mockResolvedValueOnce([['bittorrent UDP:123'], ['BITTORRENT2']])
    .mockRejectedValueOnce(new Error('timeout'))
    .mockResolvedValueOnce([['BITTORRENT UDP:80']])
    .mockResolvedValueOnce([['BITTORRENT TCP:80']])
  expect(await trackerPreferences([options.announce])).toEqual([])
  expect(await trackerPreferences([options.announce])).toEqual([options.announce])
  expect(await trackerPreferences([options.announce])).toEqual([options.announce])
  expect(await trackerPreferences(['https://tracker.example/announce'])).toEqual([])
  expect(await trackerPreferences(['udp://tracker.example:1337/announce'])).toEqual([
    'http://tracker.example:80/announce',
  ])
})

test('BEP 34 is opt-in and bypasses proxies, literal addresses and WebSockets', async () => {
  const txt = vi.spyOn(Resolver.prototype, 'resolveTxt').mockResolvedValue([])
  const direct = new Client(options)
  const proxy = new Client({ ...options, dnsPreferences: true, proxyOpts: {} })
  direct.destroy()
  proxy.destroy()
  const skip = [
    'http://127.0.0.1/announce',
    'udp://[::1]:80',
    'wss://tracker.example',
    'http://abc.onion/announce',
  ]
  expect(await trackerPreferences(skip)).toEqual(skip)
  vi.stubEnv('NODE_USE_ENV_PROXY', '1')
  expect(await trackerPreferences([options.announce])).toEqual([options.announce])
  expect(txt).not.toHaveBeenCalled()
})

test('BEP 34 resolves before start and scrape for both hybrid swarms', async () => {
  const txt = vi
    .spyOn(Resolver.prototype, 'resolveTxt')
    .mockResolvedValue([['BITTORRENT UDP:1337']])
  const http = vi.spyOn(HTTPTracker.prototype, 'announce').mockImplementation(() => {})
  const udp = vi.spyOn(UDPTracker.prototype, 'announce').mockImplementation(() => {})
  const scrape = vi.spyOn(UDPTracker.prototype, 'scrape').mockImplementation(() => {})
  const client = new Client({ ...options, infoHashV2: 'c'.repeat(40), dnsPreferences: true })
  try {
    client.start()
    client.scrape()
    await vi.waitFor(() => expect(scrape).toHaveBeenCalledTimes(2))
    expect(txt).toHaveBeenCalledOnce()
    expect(http).not.toHaveBeenCalled()
    expect(udp).toHaveBeenCalledTimes(2)
    expect(udp.mock.contexts[0]).toMatchObject({
      announceUrl: 'udp://tracker.example:1337/announce',
    })
    client.stop()
    expect(udp).toHaveBeenLastCalledWith(expect.objectContaining({ event: 'stopped' }))
  } finally {
    client.destroy()
  }
})

test('BEP 34 denial signals tracker failover and destroy suppresses pending requests', async () => {
  vi.spyOn(Resolver.prototype, 'resolveTxt').mockResolvedValue([['BITTORRENT DENY ALL']])
  const http = vi.spyOn(HTTPTracker.prototype, 'announce').mockImplementation(() => {})
  const failure = vi.fn()
  const client = new Client({ ...options, dnsPreferences: true })
  client.on('trackerError', failure)
  client.start()
  const other = new Client({ ...options, dnsPreferences: true })
  other.on('trackerError', failure)
  other.start()
  other.destroy()
  await vi.waitFor(() => expect(failure).toHaveBeenCalledOnce())
  expect(http).not.toHaveBeenCalled()
  client.destroy()
})

test('BEP 34 drops only denied trackers and releases the lookup after completion', async () => {
  const txt = vi
    .spyOn(Resolver.prototype, 'resolveTxt')
    .mockResolvedValueOnce([['BITTORRENT DENY ALL']])
    .mockResolvedValueOnce([['BITTORRENT TCP:80']])
  const other = 'http://other.example/announce'
  expect(await trackerPreferences([options.announce, other])).toEqual([other])
  txt.mockResolvedValueOnce([['BITTORRENT TCP:80']])
  expect(await trackerPreferences([options.announce])).toEqual([options.announce])
  expect(txt).toHaveBeenCalledTimes(3)
})
