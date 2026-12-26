import { createSocket } from 'node:dgram'
import { once } from 'node:events'
import { createServer } from 'node:net'

import { SocksClient } from 'socks'
import { expect, test } from 'vitest'

import { Client } from '../../src/tracker/index.js'

test('UDP scrape keeps the SOCKS5 control socket open and decodes the relay frame', async (): Promise<void> => {
  const host = '127.0.0.1'
  const relay = createSocket('udp4')
  relay.bind(0, host)
  await once(relay, 'listening')
  const proxy = createServer((socket) => {
    socket.once('data', () => {
      socket.write(Buffer.from([5, 0]))
      socket.once('data', (request: Buffer) => {
        if (request[1] !== 3) return void socket.destroy()
        const reply = Buffer.from([5, 0, 0, 1, 127, 0, 0, 1, 0, 0])
        reply.writeUInt16BE(relay.address().port, 8)
        socket.write(reply)
      })
    })
  })
  proxy.listen(0, host)
  await once(proxy, 'listening')
  const address = proxy.address()
  if (!address || typeof address === 'string') throw new Error('Expected TCP proxy')
  const actions: number[] = []
  relay.on('message', (message, sender) => {
    const { data, remoteHost } = SocksClient.parseUDPFrame(message)
    const action = data.readUInt32BE(8)
    actions.push(action)
    const reply = Buffer.alloc(action === 0 ? 16 : 20)
    data.copy(reply, 0, 8, 16)
    if (action === 2) reply.writeUInt32BE(42, 8)
    relay.send(SocksClient.createUDPFrame({ remoteHost, data: reply }), sender.port, sender.address)
  })
  const infoHash = '0123456789abcdef0123456789abcdef01234567'
  const client = new Client({
    infoHash,
    peerId: Buffer.from('01234567890123456789'),
    port: 6881,
    announce: 'udp://tracker.invalid:6969',
    proxyOpts: { socksProxy: { proxy: { type: 5, host, port: address.port } } },
  })
  try {
    const result = await new Promise<unknown>((resolve, reject) => {
      client.once('warning', reject)
      client.once('error', reject)
      client.once('scrape', resolve)
      client.scrape()
    })
    expect(actions).toEqual([0, 2])
    expect(result).toMatchObject({ infoHash, complete: 42 })
  } finally {
    client.destroy()
    proxy.close()
    relay.close()
  }
})
