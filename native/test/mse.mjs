import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/create/dist/index.js'
import { ZTorrent } from '../../packages/node/dist/index.js'

const store = createRequire(new URL('../../packages/node/package.json', import.meta.url))(
  'memory-chunk-store'
)
const options = {
  dht: false,
  tracker: false,
  lsd: false,
  utp: false,
  natUpnp: false,
  natPmp: false,
  webSeeds: false,
  secure: true,
}
async function transfer(protocolVersion) {
  const root = await mkdtemp(join(tmpdir(), 'zt-mse-'))
  const script = join(import.meta.dirname, 'wire.py')
  const data = randomBytes(32768 * 9 + 17)
  const source = new ZTorrent(options)
  const target = new ZTorrent(options)
  let peer
  let closed
  try {
    const meta = await promisify(createTorrent)(Buffer.from(data), {
      name: 'x',
      protocolVersion,
      announce: [],
      pieceLength: 32768,
    })
    await writeFile(join(root, 'payload'), data)
    await writeFile(join(root, 'meta.torrent'), meta)
    const seed = source.add(meta, { store })
    await once(seed, 'ready')
    await seed.load([[data]])
    await promisify(execFile)(
      'python3',
      [script, root, String(source.torrentPort), seed.magnetURI],
      {
        timeout: 18000,
      }
    )
    console.log(protocolVersion, 'Encrypted magnet and payload Node → Rust passed')
    peer = spawn('python3', [script, root, ''], {
      stdio: ['pipe', 'pipe', 'inherit'],
      timeout: 15000,
    })
    closed = once(peer, 'close')
    const lines = createInterface({ input: peer.stdout })
    const [addr] = await Promise.race([
      once(lines, 'line'),
      closed.then(() => {
        throw new Error('Rust MSE seed exited before serving')
      }),
    ])
    const copy = target.add(meta, { store })
    await once(copy, 'ready')
    const done = once(copy, 'done', { signal: AbortSignal.timeout(9000) })
    copy.addPeer(addr)
    await done
    assert.deepEqual(Buffer.from(await copy.files[0].arrayBuffer()), data)
    console.log(protocolVersion, 'Encrypted payload Rust → Node passed')
  } finally {
    peer?.stdin.end()
    await Promise.all([source, target].map((c) => promisify(c.destroy.bind(c))()))
    if (closed) await closed
    await rm(root, { recursive: true, force: true })
  }
}

for (const version of ['v1', 'v2', 'hybrid']) await transfer(version)
