import type { Torrent } from '@z-torrent/core'
import { DHT } from '@z-torrent/node/dht'
import { fixtures } from '@z-torrent/fixtures'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { series } from './series.js'
import { test } from 'vitest'
import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS } from '../common.js'

test('private torrent should not use DHT', async () => {
  const dhtServer = new DHT({ bootstrap: false })

  dhtServer.on('error', (err) => {
    throw err
  })
  dhtServer.on('warning', (err) => {
    throw err
  })

  let client: ZTorrent

  await new Promise<void>((resolve, reject) => {
    series(
      [
        (cb) => {
          dhtServer.listen(() => cb(null))
        },

        (cb) => {
          client = new ZTorrent({
            ...LOCAL_CLIENT_OPTIONS,
            webSeeds: false,
            dht: { bootstrap: `127.0.0.1:${dhtServer.address().port}` },
          })

          client.on('error', (err) => {
            throw err
          })
          client.on('warning', (err) => {
            throw err
          })

          const torrent = client.add(fixtures.bunny.parsedTorrent!, {
            store: MemoryChunkStore,
          })

          torrent.on('dhtAnnounce', () => {
            throw new Error('client announced to dht')
          })

          client.on('torrent', (t: Torrent) => {
            if (t.discovery && 'dht' in t.discovery && !t.discovery.dht) {
              cb(null)
            }
          })
        },
      ],
      (err) => {
        if (err) {
          reject(err)
          return
        }
        dhtServer.destroy((err?: Error | null) => {
          if (err) reject(err)
        })
        client.destroy((err?: Error | null) => {
          if (err) reject(err)
          else resolve()
        })
      }
    )
  })
})

test('public torrent should use DHT', async () => {
  const dhtServer = new DHT({ bootstrap: false })

  dhtServer.on('error', (err) => {
    throw err
  })
  dhtServer.on('warning', (err) => {
    throw err
  })

  let client: ZTorrent

  await new Promise<void>((resolve, reject) => {
    series(
      [
        (cb) => {
          dhtServer.listen(() => cb(null))
        },

        (cb) => {
          client = new ZTorrent({
            ...LOCAL_CLIENT_OPTIONS,
            webSeeds: false,
            dht: { bootstrap: `127.0.0.1:${dhtServer.address().port}` },
          })

          client.on('error', (err) => {
            throw err
          })
          client.on('warning', (err) => {
            throw err
          })

          const torrent = client.add(fixtures.leaves.parsedTorrent!, {
            store: MemoryChunkStore,
          })

          torrent.on('dhtAnnounce', () => {
            cb(null)
          })

          client.on('torrent', (t: Torrent) => {
            if (!t.client.dht) {
              throw new Error('dht server is null')
            }
          })
        },
      ],
      (err) => {
        if (err) {
          reject(err)
          return
        }
        dhtServer.destroy((err?: Error | null) => {
          if (err) reject(err)
        })
        client.destroy((err?: Error | null) => {
          if (err) reject(err)
          else resolve()
        })
      }
    )
  })
})

test('public torrent with forced private option should not use DHT', async () => {
  const dhtServer = new DHT({ bootstrap: false })

  dhtServer.on('error', (err) => {
    throw err
  })
  dhtServer.on('warning', (err) => {
    throw err
  })

  let client: ZTorrent

  await new Promise<void>((resolve, reject) => {
    series(
      [
        (cb) => {
          dhtServer.listen(() => cb(null))
        },

        (cb) => {
          client = new ZTorrent({
            ...LOCAL_CLIENT_OPTIONS,
            webSeeds: false,
            dht: { bootstrap: `127.0.0.1:${dhtServer.address().port}` },
          })

          client.on('error', (err) => {
            throw err
          })
          client.on('warning', (err) => {
            throw err
          })

          const torrent = client.add(fixtures.leaves.parsedTorrent!, {
            private: true,
            store: MemoryChunkStore,
          })

          torrent.on('dhtAnnounce', () => {
            throw new Error('client announced to dht')
          })

          client.on('torrent', (t: Torrent) => {
            if (t.discovery && 'dht' in t.discovery && !t.discovery.dht) {
              cb(null)
            }
          })
        },
      ],
      (err) => {
        if (err) {
          reject(err)
          return
        }
        dhtServer.destroy((err?: Error | null) => {
          if (err) reject(err)
        })
        client.destroy((err?: Error | null) => {
          if (err) reject(err)
          else resolve()
        })
      }
    )
  })
})

test('private torrent with forced public option should use DHT', async () => {
  const dhtServer = new DHT({ bootstrap: false })

  dhtServer.on('error', (err) => {
    throw err
  })
  dhtServer.on('warning', (err) => {
    throw err
  })

  let client: ZTorrent

  await new Promise<void>((resolve, reject) => {
    series(
      [
        (cb) => {
          dhtServer.listen(() => cb(null))
        },

        (cb) => {
          client = new ZTorrent({
            ...LOCAL_CLIENT_OPTIONS,
            webSeeds: false,
            dht: { bootstrap: `127.0.0.1:${dhtServer.address().port}` },
          })

          client.on('error', (err) => {
            throw err
          })
          client.on('warning', (err) => {
            throw err
          })

          const torrent = client.add(fixtures.bunny.parsedTorrent!, {
            private: false,
            store: MemoryChunkStore,
          })

          torrent.on('dhtAnnounce', () => {
            cb(null)
          })

          client.on('torrent', (t: Torrent) => {
            if (!t.client.dht) {
              throw new Error('dht server is null')
            }
          })
        },
      ],
      (err) => {
        if (err) {
          reject(err)
          return
        }
        dhtServer.destroy((err?: Error | null) => {
          if (err) reject(err)
        })
        client.destroy((err?: Error | null) => {
          if (err) reject(err)
          else resolve()
        })
      }
    )
  })
})
