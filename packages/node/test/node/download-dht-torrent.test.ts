import type { Torrent } from '@z-torrent/core'
import fs from 'fs'
import { DHT } from '@z-torrent/node/dht'
import { fixtures } from '@z-torrent/fixtures'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { series } from './series.js'
import { test, expect } from 'vitest'
import { ZTorrent } from '../../dist/index.js'
import { LIVE_NETWORK, LIVE_TEST_TIMEOUT_MS } from '../common.js'

test.skipIf(!LIVE_NETWORK)(
  'Download using DHT (via .torrent file)',
  { timeout: LIVE_TEST_TIMEOUT_MS },
  async () => {
    const dhtServer = new DHT({ bootstrap: false })

    dhtServer.on('error', (err) => {
      throw err
    })
    dhtServer.on('warning', (err) => {
      throw err
    })

    let client1: ZTorrent
    let client2: ZTorrent

    await new Promise<void>((resolve, reject) => {
      series(
        [
          (cb) => {
            dhtServer.listen(() => cb(null))
          },

          (cb) => {
            let announced = false
            let loaded = false
            let noPeersFound = false

            client1 = new ZTorrent({
              tracker: false,
              lsd: false,
              dht: { bootstrap: `127.0.0.1:${dhtServer.address().port}` },
              utPex: false,
            })

            client1.on('error', (err) => {
              throw err
            })
            client1.on('warning', (err) => {
              throw err
            })

            const torrent = client1.add(fixtures.leaves.parsedTorrent!, {
              store: MemoryChunkStore,
            })

            torrent.on('ready', () => {
              expect(torrent.name).toBe('Leaves of Grass by Walt Whitman.epub')
              expect(torrent.files.map((f) => f.name)).toEqual([
                'Leaves of Grass by Walt Whitman.epub',
              ])
            })

            torrent
              .load(fs.createReadStream(fixtures.leaves.contentPath), (err) => {
                loaded = true
                maybeDone(err ?? null)
              })
              .catch(reject)

            torrent.on('dhtAnnounce', () => {
              announced = true
              maybeDone(null)
            })

            torrent.on('noPeers', (announceType: string) => {
              expect(announceType).toBe('dht')
              noPeersFound = true
              maybeDone(null)
            })

            function maybeDone(err: Error | null) {
              if ((announced && loaded && noPeersFound) || err) cb(err)
            }
          },

          (cb) => {
            client2 = new ZTorrent({
              tracker: false,
              lsd: false,
              dht: { bootstrap: `127.0.0.1:${dhtServer.address().port}` },
              utPex: false,
            })

            client2.on('error', (err) => {
              throw err
            })
            client2.on('warning', (err) => {
              throw err
            })

            client2.on('torrent', async (torrent: Torrent) => {
              let torrentDone = false
              let gotBuffer = false
              function maybeDone() {
                if (torrentDone && gotBuffer) cb(null)
              }

              torrent.once('done', () => {
                torrentDone = true
                maybeDone()
              })

              for (const file of torrent.files) {
                try {
                  const ab = await file.arrayBuffer()
                  expect(new Uint8Array(ab)).toEqual(new Uint8Array(fixtures.leaves.content))
                } catch (err) {
                  if (err) throw err
                }
                gotBuffer = true
                maybeDone()
              }
            })

            client2.add(fixtures.leaves.parsedTorrent!, { store: MemoryChunkStore })
          },
        ],
        (err) => {
          if (err) {
            reject(err)
            return
          }
          client1.destroy((err?: Error | null) => {
            if (err) reject(err)
          })
          client2.destroy((err?: Error | null) => {
            if (err) reject(err)
          })
          dhtServer.destroy((err?: Error | null) => {
            if (err) reject(err)
            else resolve()
          })
        }
      )
    })
  }
)
