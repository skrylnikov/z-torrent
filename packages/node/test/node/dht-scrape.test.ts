import { MemoryChunkStore } from '@z-torrent/core/utils'
import { fixtures } from '@z-torrent/fixtures'
import { DHT } from '@z-torrent/node/dht'
import { expect, onTestFinished, test } from 'vitest'

import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS } from '../common.js'

test('client.dhtScrape rejects known private torrents and announces only verified seeds', async () => {
  const server = new DHT({ bootstrap: false })
  onTestFinished(() => new Promise<void>((resolve) => server.destroy(resolve)))
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const client = new ZTorrent({
    ...LOCAL_CLIENT_OPTIONS,
    tcpHost: '127.0.0.1',
    utp: false,
    dht: { bootstrap: false },
  })
  onTestFinished(() => new Promise<void>((resolve) => client.destroy(resolve)))
  client.dht!.addNode({ id: server.nodeId, host: '127.0.0.1', port: server.address().port })
  const secret = client.add(fixtures.bunny.torrent!, {
    store: MemoryChunkStore,
    private: true,
    skipVerify: true,
  })
  await new Promise<void>((resolve) => secret.once('ready', resolve))
  await expect(client.dhtScrape(secret.infoHash.toUpperCase())).rejects.toThrow('private')
  const torrent = client.add(fixtures.leaves.torrent!, {
    store: MemoryChunkStore,
    skipVerify: true,
  })
  await new Promise<void>((resolve) => torrent.once('dhtAnnounce', resolve))
  const sample = await client.dhtSample('127.0.0.1:' + server.address().port)
  expect(sample?.samples).toEqual([torrent.infoHash])
  expect(await client.dhtScrape(torrent.infoHash)).toEqual({ seeds: 1, peers: 0, responses: 1 })
})
