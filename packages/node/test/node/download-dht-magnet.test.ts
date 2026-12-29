import fs from 'node:fs'

import networkAddress from 'network-address'
import { test, expect } from 'vitest'

import type { Torrent } from '@z-torrent/core'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { fixtures } from '@z-torrent/fixtures'
import { DHT } from '@z-torrent/node/dht'

import { ZTorrent } from '../../dist/index.js'
import { series } from './series.js'

test.each(['127.0.0.1', '::1'])('Download using DHT (via magnet uri) on %s', async (host) => {
  const endpoint = host === '::1' ? '[::1]' : host
  const dhtServer = new DHT({ bootstrap: false })

  dhtServer.on('error', (err) => {
    throw err
  })
  dhtServer.on('warning', (err) => {
    throw err
  })

  const createClient = (): ZTorrent =>
    new ZTorrent({
      ...(host === '::1' ? { tcpHost: host } : {}),
      natUpnp: false,
      natPmp: false,
      tracker: false,
      lsd: false,
      dht: {
        bootstrap: `${endpoint}:${dhtServer.address().port}`,
        host: host === '::1' ? host : networkAddress.ipv4(),
      },
    })

  let client1: ZTorrent
  let client2: ZTorrent

  await new Promise<void>((resolve, reject) => {
    series(
      [
        (cb) => {
          dhtServer.listen(0, host, () => cb(null))
        },

        (cb) => {
          let announced = false
          let loaded = false

          client1 = createClient()

          client1.dht!.once('listening', () => {
            expect(client1.dhtPort).toBe(client1.dht?.address()?.port)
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

          torrent.on('dhtAnnounce', () => {
            announced = true
            maybeDone()
          })

          torrent.on('ready', () => {
            expect(torrent.name).toBe('Leaves of Grass by Walt Whitman.epub')
            expect(torrent.files.map((f) => f.name)).toEqual([
              'Leaves of Grass by Walt Whitman.epub',
            ])
          })

          torrent
            .load(fs.createReadStream(fixtures.leaves.contentPath), (err) => {
              if (err) throw err
              loaded = true
              maybeDone()
            })
            .catch(reject)

          function maybeDone() {
            if (announced && loaded) cb(null)
          }
        },

        (cb) => {
          let gotBuffer = false
          let gotDone = false

          client2 = createClient()

          client2.on('error', (err) => {
            throw err
          })
          client2.on('warning', (err) => {
            throw err
          })

          client2.on('torrent', async (torrent: Torrent) => {
            torrent.once('done', () => {
              gotDone = true
              maybeDone()
            })

            try {
              const ab = await torrent.files[0]!.arrayBuffer()
              expect(new Uint8Array(ab)).toEqual(new Uint8Array(fixtures.leaves.content))
            } catch (err) {
              if (err) throw err
            }

            gotBuffer = true
            maybeDone()
          })

          client2.add(fixtures.leaves.magnetURI!, { store: MemoryChunkStore })

          function maybeDone() {
            if (gotBuffer && gotDone) cb(null)
          }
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
})
