import { fixtures } from '@z-torrent/fixtures'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import dgram from 'dgram'
import { test, expect } from 'vitest'
import { LOCAL_CLIENT_OPTIONS } from '../common.js'
import { ZTorrent } from '../../dist/index.js'

test('client.conn-pool: use TCP when uTP disabled', async () => {
  const client1 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })
  const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })

  client1.on('error', (err: Error) => {
    throw err
  })
  client1.on('warning', (err: Error) => {
    throw err
  })

  client2.on('error', (err: Error) => {
    throw err
  })
  client2.on('warning', (err: Error) => {
    throw err
  })

  client2.seed(fixtures.leaves.content, {
    name: 'Leaves of Grass by Walt Whitman.epub',
    announce: [],
  })

  await new Promise<void>((resolve, reject) => {
    client2.on('listening', () => {
      const torrent = client1.add(fixtures.leaves.parsedTorrent.infoHash, {
        store: MemoryChunkStore,
      })

      let order = 0

      torrent.on('infoHash', () => {
        torrent.addPeer(`127.0.0.1:${client2.torrentPort}`)
        expect(++order).toBe(1)
      })

      torrent.on('metadata', () => {
        expect(++order).toBe(2)
      })

      torrent.on('ready', () => {
        expect(++order).toBe(3)
      })

      torrent.on('done', () => {
        expect(++order).toBe(4)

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
})

test('client.conn-pool: use uTP when TCP is unavailable', async () => {
  const client1 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: true })
  const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: true })
  if (ZTorrent.UTP_SUPPORT) {
    const connect = client1.platform.connectPeer!.bind(client1.platform)
    client1.platform.connectPeer = (opts, type, client) =>
      type === 'tcp' ? null : connect(opts, type, client)
  }

  client1.on('error', (err: Error) => {
    throw err
  })
  client1.on('warning', (err: Error) => {
    throw err
  })

  client2.on('error', (err: Error) => {
    throw err
  })
  client2.on('warning', (err: Error) => {
    throw err
  })

  client2.seed(fixtures.leaves.content, {
    name: 'Leaves of Grass by Walt Whitman.epub',
    announce: [],
  })

  await new Promise<void>((resolve, reject) => {
    client2.on('listening', () => {
      const torrent = client1.add(fixtures.leaves.parsedTorrent.infoHash, {
        store: MemoryChunkStore,
      })

      let order = 0

      torrent.on('infoHash', () => {
        torrent.addPeer(`127.0.0.1:${client2.torrentPort}`)
        expect(++order).toBe(1)
      })

      torrent.on('metadata', () => {
        expect(++order).toBe(2)
      })

      torrent.on('ready', () => {
        expect(++order).toBe(3)
      })

      torrent.on('done', () => {
        if (ZTorrent.UTP_SUPPORT) {
          expect(torrent.wires[0]!.type).toBe('utpOutgoing')
          expect(torrent.wires[0]!.remotePort).toBe(client2.torrentPort)
          expect(client2.torrents[0]!.wires[0]!.remotePort).toBe(client1.torrentPort)
        }
        expect(++order).toBe(4)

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
})

test('client.conn-pool: adding IPv6 peer when uTP enabled should fallback to TCP', async () => {
  const client1 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: true })
  const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: true })

  client1.on('error', (err: Error) => {
    throw err
  })
  client1.on('warning', (err: Error) => {
    throw err
  })

  client2.on('error', (err: Error) => {
    throw err
  })
  client2.on('warning', (err: Error) => {
    throw err
  })

  client2.seed(fixtures.leaves.content, {
    name: 'Leaves of Grass by Walt Whitman.epub',
    announce: [],
  })

  await new Promise<void>((resolve, reject) => {
    client2.on('listening', () => {
      const torrent = client1.add(fixtures.leaves.parsedTorrent.infoHash, {
        store: MemoryChunkStore,
      })

      let order = 0

      torrent.on('infoHash', () => {
        torrent.addPeer(`[::1]:${client2.torrentPort}`)
        expect(++order).toBe(1)
      })

      torrent.on('metadata', () => {
        expect(++order).toBe(2)
      })

      torrent.on('ready', () => {
        expect(++order).toBe(3)
      })

      torrent.on('done', () => {
        expect(++order).toBe(4)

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
})

test('client.conn-pool: fallback to TCP when uTP server failed', async () => {
  const server = dgram.createSocket('udp4')
  await new Promise<void>((resolve, reject) => {
    server.once('error', reject)
    server.bind(0, resolve)
  })

  const client1 = new ZTorrent({
    ...LOCAL_CLIENT_OPTIONS,
    utp: true,
    torrentPort: server.address()!.port,
  })
  const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false })

  client1.on('error', (err: Error) => {
    expect(err.toString()).toMatch(/address already in use|Failed to listen/)
  })
  client1.on('warning', (err: Error) => {
    throw err
  })

  client2.on('error', (err: Error) => {
    throw err
  })
  client2.on('warning', (err: Error) => {
    throw err
  })

  client2.seed(fixtures.leaves.content, {
    name: 'Leaves of Grass by Walt Whitman.epub',
    announce: [],
  })

  await new Promise<void>((resolve, reject) => {
    client2.on('listening', () => {
      const torrent = client1.add(fixtures.leaves.parsedTorrent.infoHash, {
        store: MemoryChunkStore,
      })

      let order = 0

      torrent.on('infoHash', () => {
        torrent.addPeer(`127.0.0.1:${client2.torrentPort}`)
        expect(++order).toBe(1)
      })

      torrent.on('metadata', () => {
        expect(++order).toBe(2)
      })

      torrent.on('ready', () => {
        expect(++order).toBe(3)
      })

      torrent.on('done', () => {
        expect(++order).toBe(4)

        client1.destroy((err?: Error | null) => {
          if (err) reject(err)
        })
        client2.destroy((err?: Error | null) => {
          if (err) reject(err)
          else resolve()
        })

        server.close()
      })
    })
  })
})

test('client.conn-pool: prefer TCP on first contact when both transports are enabled', async () => {
  const client1 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: true })
  const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: true })

  client1.on('error', (err: Error) => {
    throw err
  })
  client1.on('warning', (err: Error) => {
    throw err
  })

  client2.on('error', (err: Error) => {
    throw err
  })
  client2.on('warning', (err: Error) => {
    throw err
  })

  client2.seed(fixtures.leaves.content, {
    name: 'Leaves of Grass by Walt Whitman.epub',
    announce: [],
  })

  await new Promise<void>((resolve, reject) => {
    client2.on('listening', () => {
      const torrent = client1.add(fixtures.leaves.parsedTorrent.infoHash, {
        store: MemoryChunkStore,
      })

      let order = 0

      torrent.on('infoHash', () => {
        torrent.addPeer(`127.0.0.1:${client2.torrentPort}`)
        expect(++order).toBe(1)
      })

      torrent.on('metadata', () => {
        expect(++order).toBe(2)
      })

      torrent.on('ready', () => {
        expect(++order).toBe(3)
      })

      torrent.on('done', () => {
        expect(torrent.wires[0]!.type).toBe('tcpOutgoing')
        expect(++order).toBe(4)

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
})
