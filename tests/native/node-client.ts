import { createClient } from '../../packages/node/dist/index.js'

export function useClient(engine: 'js' | 'rust', payload: Buffer): void {
  const client = createClient({ engine })
  client.on('error', (err: Error) => console.error(err))
  const job = client.add(payload, (torrent) => {
    torrent.addPeer('127.0.0.1:10101')
    torrent.on('download', (bytes: number) => console.log(bytes))
    torrent.select(0, 0, 1)
  })
  job.once('done', async () => {
    await job.files[0].arrayBuffer({ start: 0, end: 3 })
    await client.remove(job.infoHash)
    client.destroy()
  })
  client.seed(payload, { name: 'test' }, (t) => console.log(t.magnetURI))
}
