import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { createRequire } from 'node:module'
import { mkdtemp, mkdir, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/create/dist/index.js'
import { DHT } from '../../packages/dht/dist/index.js'
import { ZTorrent } from '../../packages/node/dist/index.js'
import { parse } from '../../packages/parse/dist/index.js'
import { Server } from '../../packages/tracker/dist/index.js'

const root = await mkdtemp(join(tmpdir(), 'zt-session-'))
const nodes = []
const tracker = new Server({ ws: false, http: true, udp: true, stats: false })
const client = new ZTorrent({
  dht: false,
  tracker: false,
  lsd: false,
  natUpnp: false,
  natPmp: false,
  utp: false,
  utPex: false,
  webSeeds: false,
  secure: false,
})
try {
  tracker.listen(0, { http: '127.0.0.1', udp: '127.0.0.1', udp6: '::1' })
  await once(tracker, 'listening')
  const data = randomBytes(2 ** 20 + 17)
  const meta = await promisify(createTorrent)(Buffer.from(data), {
    name: 'test.bin',
    info: { source: 'm'.repeat(32768) },
    pieceLength: 32768,
    announce: [],
    protocolVersion: 'v1',
  })
  const { infoHash } = await parse.decode(meta)
  const store = createRequire(new URL('../../packages/node/package.json', import.meta.url))(
    'memory-chunk-store'
  )
  const torrent = client.add(meta, { store })
  await once(torrent, 'ready')
  await new Promise((resolve, reject) =>
    torrent.load([[data]], (err) => (err ? reject(err) : resolve()))
  )
  await mkdir(join(root, 'seed'))
  await writeFile(join(root, 'seed', 'test.bin'), data)
  await writeFile(join(root, 'test.torrent'), meta)

  // The router returns a node close to the test swarm. No public bootstrap hosts.
  const near = Buffer.from(infoHash, 'hex')
  near[19] ^= 1
  for (const nodeId of [randomBytes(20), near]) {
    const node = new DHT({ bootstrap: false, nodeId })
    nodes.push(node)
    await new Promise((resolve) => node.listen(0, '127.0.0.1', resolve))
  }
  const [router, storage] = nodes
  router.addNode({ host: '127.0.0.1', port: storage.address().port, id: storage.nodeId })
  let announced = false
  let lookups = 0
  storage.on('get_peers', () => {
    lookups++
  })
  storage.on('announce', (_, hash) => {
    if (hash.toString('hex') === infoHash) announced = true
  })
  const { stdout } = await promisify(execFile)(
    'python3',
    [
      join(import.meta.dirname, 'session.py'),
      root,
      infoHash,
      String(router.address().port),
      String(client.torrentPort),
      `http://127.0.0.1:${tracker.http.address().port}/announce`,
      `udp://127.0.0.1:${tracker.udp4.address().port}/announce`,
    ],
    { timeout: 60000 }
  )
  assert(announced)
  assert(lookups >= 2)
  console.log(stdout.trim())
} finally {
  await promisify(client.destroy.bind(client))()
  await promisify(tracker.close.bind(tracker))()
  await Promise.all(nodes.map((dht) => new Promise((resolve) => dht.destroy(resolve))))
  await rm(root, { recursive: true, force: true })
}
