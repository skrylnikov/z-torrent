import { createSocket } from 'node:dgram'
import { lookup } from 'node:dns/promises'
import { once } from 'node:events'

import { expect, test, vi } from 'vitest'

import { waitForEvent, listeningPort } from '../common.js'
import { Client, Server } from '../../src/tracker/index.js'

const options = {
  infoHash: '0123456789abcdef0123456789abcdef01234567',
  peerId: Buffer.from('01234567890123456789'),
  port: 6881,
}

test.each(['udp', 'http'])('%s IPv6-only announce, peer address and scrape', async (protocol) => {
  const server = new Server({
    http: protocol === 'http',
    udp: protocol === 'udp',
    ws: false,
    stats: false,
  })
  server.listen(0, '::1')
  await waitForEvent(server, 'listening')
  const port = listeningPort(server.udp6 ?? server.http)
  const client = new Client({ ...options, announce: `${protocol}://[::1]:${port}/announce` })
  try {
    const peer = waitForEvent(client, 'peer')
    client.start()
    expect(await peer).toEqual(['[::1]:6881'])
    const scrape = waitForEvent(client, 'scrape')
    client.scrape()
    expect((await scrape)[0]).toMatchObject({ infoHash: options.infoHash, incomplete: 1 })
  } finally {
    client.destroy()
    server.close()
  }
})

test.each(['udp', 'http'])(
  '%s announces to both localhost families with the same key',
  async (protocol) => {
    const families = await lookup('localhost', { all: true })
    if (new Set(families.map((a) => a.family)).size < 2) return
    const udp = protocol === 'udp'
    const server = new Server({ http: !udp, udp, ws: false, stats: false })
    const probe = createSocket('udp4')
    probe.bind(0, '127.0.0.1')
    await once(probe, 'listening')
    const port = probe.address().port
    await new Promise<void>((resolve) => probe.close(resolve))
    server.listen(udp ? port : 0, { udp: '127.0.0.1', udp6: '::1', http: '::' })
    await waitForEvent(server, 'listening')
    const bound = listeningPort(server.http ?? server.udp4)
    const client = new Client({ ...options, announce: `${protocol}://localhost:${bound}/announce` })
    const seen = new Map<string, number>()
    const error = vi.fn()
    client.on('trackerError', error)
    server.on('start', (addr: string, params: { key: unknown }) =>
      seen.set(addr, Number(params.key))
    )
    try {
      client.start()
      await vi.waitFor(() => expect(seen.size).toBe(2))
      expect(seen.get('127.0.0.1:6881')).toBeGreaterThanOrEqual(0)
      expect(seen.get('[::1]:6881')).toBe(seen.get('127.0.0.1:6881'))
      expect(error).not.toHaveBeenCalled()
    } finally {
      client.destroy()
      server.close()
    }
  }
)

test('one unavailable family does not fail a working HTTP tracker', async () => {
  const server = new Server({ udp: false, ws: false, stats: false })
  server.listen(0, '127.0.0.1')
  await waitForEvent(server, 'listening')
  const client = new Client({
    ...options,
    announce: `http://localhost:${listeningPort(server.http)}/announce`,
  })
  const error = vi.fn()
  client.on('trackerError', error)
  try {
    const peer = waitForEvent(client, 'peer')
    client.start()
    expect(await peer).toEqual(['127.0.0.1:6881'])
    await new Promise<void>((resolve) => client.destroy(() => resolve()))
    expect(error).not.toHaveBeenCalled()
  } finally {
    client.destroy()
    server.close()
  }
})

test.each(['udp', 'http'])('%s honors a specific IPv6 listener for a domain', async (protocol) => {
  if (!(await lookup('localhost', { all: true })).some((a) => a.family === 6)) return
  const server = new Server({
    udp: protocol === 'udp',
    http: protocol === 'http',
    ws: false,
    stats: false,
  })
  server.listen(0, '::1')
  await waitForEvent(server, 'listening')
  const port = listeningPort(server.http ?? server.udp6)
  const client = new Client({
    ...options,
    localAddress: '::1',
    announce: `${protocol}://localhost:${port}/announce`,
  })
  try {
    const peer = waitForEvent(client, 'peer')
    client.start()
    expect(await peer).toEqual(['[::1]:6881'])
  } finally {
    client.destroy()
    server.close()
  }
})
