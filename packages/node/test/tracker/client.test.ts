import { createTrackerClient, type ScrapeResponse } from '@z-torrent/core/tracker'
import { waitForEvent } from '../common.js'
import { Agent } from 'node:http'

import { test, expect, vi } from 'vitest'

import { fixtures } from '@z-torrent/fixtures'

import { Client, type Server } from '../../src/tracker/index.js'
import { HTTPTracker } from '../../src/tracker/client/http-tracker.js'
import { UDPTracker } from '../../src/tracker/client/udp-tracker.js'
import common from './common.js'
import { testWrtc } from './helpers.js'

const peerId1 = Buffer.from('01234567890123456789')
const peerId2 = Buffer.from('12345678901234567890')
const peerId3 = Buffer.from('23456789012345678901')
const port = 6881

test('without WebRTC a mixed tracker list still announces over HTTP and UDP', async () => {
  const NoWebRTC = createTrackerClient(HTTPTracker, UDPTracker, null)
  const http = vi.spyOn(HTTPTracker.prototype, 'announce').mockImplementation(() => {})
  const udp = vi.spyOn(UDPTracker.prototype, 'announce').mockImplementation(() => {})
  const client = new NoWebRTC({
    infoHash: fixtures.leaves.parsedTorrent.infoHash,
    peerId: peerId1,
    port,
    announce: ['http://localhost:9000', 'udp://localhost:9001', 'wss://localhost:9002'],
  })
  try {
    const warning = vi.fn()
    client.on('warning', warning)
    client.update()
    await Promise.resolve()
    expect(http).toHaveBeenCalledOnce()
    expect(udp).toHaveBeenCalledOnce()
    expect(warning).toHaveBeenCalledExactlyOnceWith(
      new Error('Unsupported tracker protocol: wss://localhost:9002')
    )
  } finally {
    http.mockRestore()
    udp.mockRestore()
    client.destroy()
  }
})

function testClientStart(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })
      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.once('update', (data: ScrapeResponse) => {
        expect(data.announce).toBe(announceUrl)
        if (serverType === 'http') expect(data).toMatchObject({ externalIp: '127.0.0.1' })
        if (serverType === 'http')
          expect(data.infoHash).toBe(fixtures.leaves.parsedTorrent.infoHash)
        expect(typeof data.complete).toBe('number')
        expect(typeof data.incomplete).toBe('number')

        client.stop()

        client.once('update', () => {
          server.close()
          client.destroy()
          resolve()
        })
      })

      client.start()
    })
  })
}

test('http: client.start()', () => testClientStart('http'))
test('udp: client.start()', () => testClientStart('udp'))
test('ws: client.start()', () => testClientStart('ws'))

function testClientStop(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })
      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.start()

      client.once('update', () => {
        client.stop()

        client.once('update', (data: ScrapeResponse) => {
          expect(data.announce).toBe(announceUrl)
          expect(typeof data.complete).toBe('number')
          expect(typeof data.incomplete).toBe('number')

          server.close()
          client.destroy()
          resolve()
        })
      })
    })
  })
}

test('http: client.stop()', () => testClientStop('http'))
test('udp: client.stop()', () => testClientStop('udp'))
test('ws: client.stop()', () => testClientStop('ws'))

function testClientStopDestroy(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })
      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.start()

      client.once('update', () => {
        client.stop()

        client.on('update', () => {
          expect.fail('client should not receive update after destroy is called')
        })

        client.destroy()

        server.once('stop', () => {
          setTimeout(() => {
            server.close()
            resolve()
          }, 100)
        })
      })
    })
  })
}

test('http: client.stop(); client.destroy()', () => testClientStopDestroy('http'))
test('udp: client.stop(); client.destroy()', () => testClientStopDestroy('udp'))
test('ws: client.stop(); client.destroy()', () => testClientStopDestroy('ws'))

function testClientUpdate(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })
      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.setInterval(500)

      client.start()

      client.once('update', () => {
        client.setInterval(500)

        client.once('update', (data: ScrapeResponse) => {
          expect(data.announce).toBe(announceUrl)
          expect(typeof data.complete).toBe('number')
          expect(typeof data.incomplete).toBe('number')
          client.stop()

          client.once('update', () => {
            server.close()
            client.destroy()
            resolve()
          })
        })
      })
    })
  })
}

test('http: client.update()', () => testClientUpdate('http'))
test('udp: client.update()', () => testClientUpdate('udp'))
test('ws: client.update()', () => testClientUpdate('ws'))

function testClientScrape(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })
      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.once('scrape', (data: ScrapeResponse) => {
        expect(data.announce).toBe(announceUrl)
        expect(typeof data.complete).toBe('number')
        expect(typeof data.incomplete).toBe('number')
        expect(typeof data.downloaded).toBe('number')

        server.close()
        client.destroy()
        resolve()
      })

      client.scrape()
    })
  })
}

test('http: client.scrape()', () => testClientScrape('http'))
test('udp: client.scrape()', () => testClientScrape('udp'))
test('ws: client.scrape()', () => testClientScrape('ws'))

function testClientAnnounceWithParams(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })

      server.on('start', (_peer, params: { testParam?: string }) => {
        expect(params.testParam).toBe('this is a test')
      })

      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.once('update', (data: ScrapeResponse) => {
        expect(data.announce).toBe(announceUrl)
        expect(typeof data.complete).toBe('number')
        expect(typeof data.incomplete).toBe('number')

        client.stop()

        client.once('update', () => {
          server.close()
          client.destroy()
          resolve()
        })
      })

      client.start({
        numwant: 1,
        testParam: 'this is a test',
      })
    })
  })
}

test('http: client.announce() with params', () => testClientAnnounceWithParams('http'))
test('ws: client.announce() with params', () => testClientAnnounceWithParams('ws'))

function testClientGetAnnounceOpts(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        getAnnounceOpts() {
          return {
            testParam: 'this is a test',
          }
        },
        wrtc: testWrtc,
      })

      server.on('start', (_peer, params: { testParam?: string }) => {
        expect(params.testParam).toBe('this is a test')
      })

      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.once('update', (data: ScrapeResponse) => {
        expect(data.announce).toBe(announceUrl)
        expect(typeof data.complete).toBe('number')
        expect(typeof data.incomplete).toBe('number')

        client.stop()

        client.once('update', () => {
          server.close()
          client.destroy()
          resolve()
        })
      })

      client.start()
    })
  })
}

test('http: client `opts.getAnnounceOpts`', () => testClientGetAnnounceOpts('http'))
test('ws: client `opts.getAnnounceOpts`', () => testClientGetAnnounceOpts('ws'))

function testClientAnnounceWithNumWant(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client1 = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: [announceUrl],
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })

      client1.on('error', (err: Error) => {
        throw err
      })
      client1.on('warning', (err: Error) => {
        throw err
      })

      client1.start()
      client1.once('update', () => {
        const client2 = new Client({
          infoHash: fixtures.leaves.parsedTorrent.infoHash,
          announce: announceUrl,
          peerId: peerId2,
          port: port + 1,
          wrtc: testWrtc,
        })

        client2.on('error', (err: Error) => {
          throw err
        })
        client2.on('warning', (err: Error) => {
          throw err
        })

        client2.start()
        client2.once('update', () => {
          const client3 = new Client({
            infoHash: fixtures.leaves.parsedTorrent.infoHash,
            announce: announceUrl,
            peerId: peerId3,
            port: port + 2,
            wrtc: testWrtc,
          })

          client3.on('error', (err: Error) => {
            throw err
          })
          client3.on('warning', (err: Error) => {
            throw err
          })

          client3.start({ numwant: 1 })
          client3.on('peer', () => {
            let num = 3
            function tryCloseServer(): void {
              num -= 1
              if (num === 0) server.close()
            }

            client1.stop()
            client1.once('update', () => {
              client1.destroy()
              tryCloseServer()
            })
            client2.stop()
            client2.once('update', () => {
              client2.destroy()
              tryCloseServer()
            })
            client3.stop()
            client3.once('update', () => {
              client3.destroy()
              tryCloseServer()
            })
            resolve()
          })
        })
      })
    })
  })
}

test('http: client announce with numwant', () => testClientAnnounceWithNumWant('http'))
test('udp: client announce with numwant', () => testClientAnnounceWithNumWant('udp'))

test('http: userAgent', () => {
  return new Promise<void>((resolve) => {
    common.createServer('http', (server, announceUrl) => {
      server.http!.on('request', (req) => {
        expect(req.headers['user-agent']?.includes('Z-Torrent')).toBeTruthy()
      })

      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        userAgent: 'Z-Torrent/0.98.0 (https://github.com/skrylnikov/z-torrent)',
        wrtc: testWrtc,
      })

      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.once('update', (data: ScrapeResponse) => {
        expect(data.announce).toBe(announceUrl)

        server.close()
        client.destroy()
        resolve()
      })

      client.start()
    })
  })
})

function testSupportedTracker(serverType: 'http' | 'udp' | 'ws'): Promise<void> {
  return new Promise<void>((resolve) => {
    common.createServer(serverType, (server, announceUrl) => {
      const client = new Client({
        infoHash: fixtures.leaves.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId: peerId1,
        port,
        wrtc: testWrtc,
      })
      client.on('error', (err: Error) => {
        throw err
      })
      client.on('warning', (err: Error) => {
        throw err
      })

      client.start()

      client.once('update', () => {
        server.close()
        client.destroy()
        resolve()
      })
    })
  })
}

test('http: valid tracker port', () => testSupportedTracker('http'))
test('udp: valid tracker port', () => testSupportedTracker('udp'))
test('ws: valid tracker port', () => testSupportedTracker('ws'))

function testUnsupportedTracker(announceUrl: string): Promise<void> {
  return new Promise<void>((resolve) => {
    const client = new Client({
      infoHash: fixtures.leaves.parsedTorrent.infoHash,
      announce: announceUrl,
      peerId: peerId1,
      port,
      wrtc: testWrtc,
    })

    client.on('error', (err: Error) => {
      throw err
    })
    client.on('warning', (err: Error) => {
      expect(err.message.includes('tracker')).toBeTruthy()

      client.destroy()
      resolve()
    })
  })
}

test('unsupported tracker protocol', () =>
  testUnsupportedTracker('badprotocol://127.0.0.1:8080/announce'))
test('http: invalid tracker port', () =>
  testUnsupportedTracker('http://127.0.0.1:69691337/announce'))
test('http: invalid tracker url', () => testUnsupportedTracker('http:'))
test('http: invalid tracker url with slash', () => testUnsupportedTracker('http://'))
test('udp: invalid tracker port', () => testUnsupportedTracker('udp://127.0.0.1:69691337'))
test('udp: invalid tracker url', () => testUnsupportedTracker('udp:'))
test('udp: invalid tracker url with slash', () => testUnsupportedTracker('udp://'))
test('ws: invalid tracker port', () => testUnsupportedTracker('ws://127.0.0.1:69691337'))
test('ws: invalid tracker url', () => testUnsupportedTracker('ws:'))
test('ws: invalid tracker url with slash', () => testUnsupportedTracker('ws://'))

async function testClientStartHttpAgent(serverType: 'http' | 'ws'): Promise<void> {
  const { server, announceUrl } = await new Promise<{ server: Server; announceUrl: string }>(
    (resolve) => {
      common.createServer(serverType, (server, announceUrl) => resolve({ server, announceUrl }))
    }
  )
  const agent = new Agent()
  const connect = vi.spyOn(agent, 'createConnection')
  const client = new Client({
    infoHash: fixtures.leaves.parsedTorrent.infoHash,
    announce: announceUrl,
    peerId: peerId1,
    port,
    wrtc: testWrtc,
    proxyOpts: { httpAgent: agent },
  })
  try {
    const nextUpdate = () => waitForEvent(client, 'update')
    const started = nextUpdate()
    client.start({ numwant: 0 })
    const [data] = await started
    expect.assert(
      data &&
        typeof data === 'object' &&
        'announce' in data &&
        'complete' in data &&
        'incomplete' in data
    )
    expect(data.announce).toBe(announceUrl)
    expect(typeof data.complete).toBe('number')
    expect(typeof data.incomplete).toBe('number')
    expect(connect).toHaveBeenCalled()
    const stopped = nextUpdate()
    client.stop()
    await stopped
  } finally {
    await new Promise<void>((resolve) => client.destroy(resolve))
    agent.destroy()
    await new Promise<void>((resolve) => server.close(resolve))
  }
}

test('http: client.start(httpAgent)', () => testClientStartHttpAgent('http'))
test('ws: client.start(httpAgent)', () => testClientStartHttpAgent('ws'))
