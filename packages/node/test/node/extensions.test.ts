import type { Torrent } from '@z-torrent/core'
import { fixtures } from '@z-torrent/fixtures'
import { test, expect } from 'vitest'
import { ZTorrent } from '../../dist/index.js'

test('extension support', async () => {
  let extendedHandshakes = 0
  let client1: ZTorrent
  let client2: ZTorrent
  let done: () => void

  class Extension {
    declare name: string
    onHandshake(): void {}
    onMessage(): void {}
    constructor(wire: import('@z-torrent/core/protocol').default) {
      wire.extendedHandshake['test'] = 'Hello, World!'
    }

    onExtendedHandshake(extendedHandshake: Record<string, unknown>) {
      extendedHandshakes += 1

      expect(Buffer.from(extendedHandshake['test'] as Uint8Array).toString()).toBe('Hello, World!')

      if (extendedHandshakes === 2) {
        let destroyed = 0
        const maybeDone = () => {
          if (++destroyed === 2) done()
        }
        client1.destroy((err?: Error | null) => {
          if (err) throw err
          maybeDone()
        })
        client2.destroy((err?: Error | null) => {
          if (err) throw err
          maybeDone()
        })
      }
    }
  }

  Extension.prototype.name = 'wt_test'

  await new Promise<void>((resolve) => {
    done = resolve
    client1 = new ZTorrent({
      dht: false,
      tracker: false,
      lsd: false,
      natUpnp: false,
      natPmp: false,
    })

    client1.on('error', (err) => {
      throw err
    })
    client1.on('warning', (err) => {
      throw err
    })

    client2 = new ZTorrent({
      dht: false,
      tracker: false,
      lsd: false,
      natUpnp: false,
      natPmp: false,
    })

    client2.on('error', (err) => {
      throw err
    })
    client2.on('warning', (err) => {
      throw err
    })

    client1.add(fixtures.leaves.parsedTorrent!, (torrent1: Torrent) => {
      torrent1.on('wire', (wire: import('@z-torrent/core/protocol').default) => {
        wire.use(Extension)
      })
      const torrent2 = client2.add(fixtures.leaves.parsedTorrent!.infoHash!)
      torrent2.on('wire', (wire: import('@z-torrent/core/protocol').default) => {
        wire.use(Extension)
      })
      torrent2.on('infoHash', () => {
        torrent2.addPeer(`127.0.0.1:${client1.torrentPort}`)
      })
    })
  })
})
