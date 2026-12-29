import { once } from 'node:events'
import { createServer, type Socket } from 'node:net'
import { promisify } from 'node:util'

import { MemoryChunkStore } from '@z-torrent/core/utils'
import { expect, test } from 'vitest'

import { createTorrent } from '../../dist/create.js'
import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS } from '../common.js'

test('coalesced unchoke starts immediately and an idle peer rescues the last block', async () => {
  const data = Buffer.from('one pending block')
  const meta = await new Promise<Uint8Array>((resolve, reject) => {
    createTorrent(data, { name: 'tiny', announce: [] }, (err, bytes) => {
      if (err || !bytes) reject(err ?? new Error('missing metainfo'))
      else resolve(bytes)
    })
  })
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, tcpHost: '127.0.0.1', utp: false })
  const torrent = client.add(meta, { store: MemoryChunkStore })
  let requests = 0
  let connections = 0
  const serve = (socket: Socket): void => {
    let bytes = Buffer.alloc(0)
    let handshake = false
    const id = ++connections
    socket.on('data', (chunk) => {
      bytes = Buffer.concat([bytes, chunk])
      if (!handshake) {
        if (bytes.length < 68) return
        handshake = true
        const hello = Buffer.from(bytes.subarray(0, 68))
        hello.fill(0, 20, 28)
        hello.fill(id, 48)
        socket.write(Buffer.concat([hello, Buffer.from([0, 0, 0, 2, 5, 128, 0, 0, 0, 1, 1])]))
        bytes = bytes.subarray(68)
      }
      while (bytes.length >= 4) {
        const length = bytes.readUInt32BE(0)
        if (bytes.length < length + 4) return
        const message = bytes.subarray(4, length + 4)
        bytes = bytes.subarray(length + 4)
        if (message[0] !== 6 || ++requests === 1) continue
        const header = Buffer.alloc(13)
        header.writeUInt32BE(data.length + 9)
        header[4] = 7
        message.copy(header, 5, 1, 9)
        socket.write(Buffer.concat([header, data]))
      }
    })
  }
  const peers = [createServer(serve), createServer(serve)]
  try {
    await new Promise<void>((resolve) => torrent.once('ready', resolve))
    const done = new Promise<void>((resolve) => torrent.once('done', resolve))
    for (const peer of peers) {
      peer.listen(0, '127.0.0.1')
      await once(peer, 'listening')
      const addr = peer.address()
      if (!addr || typeof addr === 'string') throw new Error('missing TCP port')
      torrent.addPeer('127.0.0.1:' + addr.port)
    }
    await done
    expect(requests).toBe(2)
    expect(torrent.received).toBeGreaterThanOrEqual(data.length)
    expect(torrent.downloaded).toBe(data.length)
  } finally {
    for (const peer of peers) peer.close()
    await promisify(client.destroy.bind(client))()
  }
}, 4000)
