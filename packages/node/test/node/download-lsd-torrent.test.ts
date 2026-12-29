import { fixtures } from '@z-torrent/fixtures'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { test } from 'vitest'
import { ZTorrent } from '../../dist/index.js'

test('Download using LSD (via .torrent file)', async () => {
  const client1 = new ZTorrent({ dht: false, tracker: false, lsd: true })
  const client2 = new ZTorrent({ dht: false, tracker: false, lsd: true })

  client1.on('error', (err) => {
    throw err
  })
  client1.on('warning', (err) => {
    throw err
  })

  client2.on('error', (err) => {
    throw err
  })
  client2.on('warning', (err) => {
    throw err
  })

  const torrent = client1.add(fixtures.leaves.parsedTorrent, { store: MemoryChunkStore })

  client1.on('torrent', () => {
    client2.seed(fixtures.leaves.content, {
      name: 'Leaves of Grass by Walt Whitman.epub',
      announce: [],
    })
  })

  await new Promise<void>((resolve, reject) => {
    torrent.on('done', () => {
      client1.destroy((err?: Error | null) => {
        if (err) reject(err)
      })
      client2.destroy((err?: Error | null) => {
        if (err) reject(err)
        else resolve()
      })
    })
  })
})
