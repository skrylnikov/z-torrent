import { fixtures } from '@z-torrent/fixtures'
import { test, expect } from 'vitest'
import { ZTorrent } from '../dist/index.js'
import type { Torrent } from '@z-torrent/core'

test('torrent.destroy: destroy and remove torrent', async () => {
  const client = new ZTorrent({
    dht: false,
    tracker: false,
    lsd: false,
    natUpnp: false,
    natPmp: false,
  })

  client.on('error', (err: Error) => {
    throw err.message
  })
  client.on('warning', (err: Error) => {
    throw err.message
  })

  const torrent: Torrent = client.add(fixtures.leaves.parsedTorrent.infoHash)
  expect(client.torrents.length).toBe(1)

  await new Promise<void>((resolve, reject) => {
    torrent.on('infoHash', () => {
      expect(torrent.infoHash).toBe(fixtures.leaves.parsedTorrent.infoHash)

      torrent.destroy((err?: Error) => {
        if (err) reject(err)
        expect(client.torrents.length).toBe(0)

        client.destroy((err?: Error) => {
          if (err) reject(err)
          else resolve()
        })
      })
    })
  })
})
