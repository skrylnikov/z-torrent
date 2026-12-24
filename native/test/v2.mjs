import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/create/dist/index.js'
import { ZTorrent } from '../../packages/node/dist/index.js'
import { parse } from '../../packages/parse/dist/index.js'

const store = createRequire(new URL('../../packages/node/package.json', import.meta.url))(
  'memory-chunk-store'
)
const root = await mkdtemp(join(tmpdir(), 'zt-bep52-'))

async function native(...args) {
  const { stdout } = await promisify(execFile)(
    'python3',
    [join(import.meta.dirname, 'v2.py'), root, ...args],
    { timeout: 30000 }
  )
  console.log(stdout.trim())
}

try {
  for (const version of ['v2', 'hybrid']) {
    await native(version)
    const source = join(root, version, 'src/bundle')
    const metadata = await promisify(createTorrent)(source, {
      announce: [],
      protocolVersion: version,
      pieceLength: 65536,
    })
    const parsed = await parse.decode(metadata)
    const rust = await parse.decode(await readFile(join(root, version + '.torrent')))
    assert.equal(rust.version, version)
    assert.equal(rust.infoHashV2, parsed.infoHashV2)
    assert.equal(rust.infoHash, parsed.infoHash)
    assert.deepEqual(rust.pieceLayersByRootHex, parsed.pieceLayersByRootHex)
    console.log(version, 'JS and Rust info hashes and layers match')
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
      const torrent = client.add(metadata, { store })
      await once(torrent, 'ready', { signal: AbortSignal.timeout(4000) })
      const data = await Promise.all(
        parsed.v2FileLayout.map(async (f) => [await readFile(join(source, ...f.path))])
      )
      await Promise.race([
        torrent.load(data),
        new Promise((_, reject) =>
          setTimeout(() => reject(new Error('Node load timed out')), 5000).unref()
        ),
      ])
      await native(version, parse.toMagnetURI(parsed), String(client.torrentPort))
    } finally {
      await promisify(client.destroy.bind(client))()
    }
  }
} finally {
  await rm(root, { recursive: true, force: true })
}
