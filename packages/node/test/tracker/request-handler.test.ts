import { test, expect } from 'vitest'
import { Client, Server } from '../../src/tracker/index.js'
import common from './common.js'
import { fixtures } from '@z-torrent/fixtures'

import { testWrtc } from './helpers.js'

const peerId = Buffer.from('01234567890123456789')

function testRequestHandler(serverType: 'http' | 'ws'): Promise<void> {
  const opts: { serverType: 'http' | 'ws' } = { serverType }

  const OriginalSwarm = Server.Swarm

  class TestSwarm extends OriginalSwarm {
    override announce(
      ...[params, cb]: Parameters<InstanceType<typeof OriginalSwarm>['announce']>
    ): void {
      super.announce(params, (err, response) => {
        if (err) {
          cb(err, response)
          return
        }
        if (response) {
          response.complete = 246
          Object.assign(response, { extraData: 'hi' })
        }
        cb(null, response)
      })
    }
  }

  const OldSwarm = Server.Swarm
  Server.Swarm = TestSwarm as typeof Server.Swarm

  return new Promise<void>((resolve) => {
    common.createServer(opts, (server, announceUrl) => {
      const client1 = new Client({
        infoHash: fixtures.alice.parsedTorrent.infoHash,
        announce: announceUrl,
        peerId,
        port: 6881,
        wrtc: testWrtc,
      })

      client1.on('error', (err) => {
        throw err
      })

      server.once('start', () => {})

      client1.once('update', (data: { complete: number; extraData: string }) => {
        expect(data.complete).toBe(246)
        expect(Buffer.from(data.extraData as string).toString()).toBe('hi')

        client1.destroy(() => {
          server.close(() => {
            resolve()
          })
        })
      })

      client1.start()
    })
  }).finally(() => {
    Server.Swarm = OldSwarm
  })
}

test('http: request handler option intercepts announce requests and responses', () =>
  testRequestHandler('http'))
test('ws: request handler option intercepts announce requests and responses', () =>
  testRequestHandler('ws'))
