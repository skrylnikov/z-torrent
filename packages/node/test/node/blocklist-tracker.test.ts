import { fixtures } from '@z-torrent/fixtures'
import { series } from './series.js'
import { test } from 'vitest'
import { Server as TrackerServer } from '@z-torrent/node/tracker'
import { ZTorrent } from '../../dist/index.js'
import { listeningPort, getDownloadPath, LIVE_NETWORK, LIVE_TEST_TIMEOUT_MS } from '../common.js'

test.skipIf(!LIVE_NETWORK)(
  'blocklist blocks peers discovered via tracker',
  { timeout: LIVE_TEST_TIMEOUT_MS },
  async () => {
    const parsedTorrent = Object.assign({}, fixtures.leaves.parsedTorrent)
    let tracker: TrackerServer
    let client1: ZTorrent
    let client2: ZTorrent

    await new Promise<void>((resolve, reject) => {
      series(
        [
          (cb) => {
            tracker = new TrackerServer({ udp: false, ws: false })

            tracker.listen(() => {
              const port = listeningPort(tracker.http)
              const announceUrl = `http://127.0.0.1:${port}/announce`
              parsedTorrent.announce = [announceUrl]
              cb(null)
            })

            tracker.once('start', () => {
              tracker.once('start', () => {})
            })
          },

          (cb) => {
            client1 = new ZTorrent({ dht: false, lsd: false })
            client1.on('error', (err) => {
              throw err
            })
            client1.on('warning', (err) => {
              throw err
            })

            const torrent1 = client1.add(parsedTorrent, {
              path: getDownloadPath('client_1', parsedTorrent.infoHash),
            })

            torrent1.on('invalidPeer', () => {
              cb(null)
            })

            torrent1.on('blockedPeer', () => {
              throw new Error('client1 should not block any peers')
            })
          },

          (cb) => {
            client2 = new ZTorrent({
              dht: false,
              lsd: false,
              blocklist: ['127.0.0.1'],
            })
            client2.on('error', (err) => {
              throw err
            })
            client2.on('warning', (err) => {
              throw err
            })

            const torrent2 = client2.add(parsedTorrent, {
              path: getDownloadPath('client_2', parsedTorrent.infoHash),
            })

            torrent2.once('blockedPeer', () => {
              torrent2.once('blockedPeer', () => {
                cb(null)
              })
            })

            torrent2.on('peer', () => {
              throw new Error('client2 should not find any peers')
            })
          },
        ],
        (err) => {
          if (err) {
            reject(err)
            return
          }
          tracker.close(() => {})
          client1.destroy((err?: Error | null) => {
            if (err) reject(err)
          })
          client2.destroy((err?: Error | null) => {
            if (err) reject(err)
            else resolve()
          })
        }
      )
    })
  }
)
