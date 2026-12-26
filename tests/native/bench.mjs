import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/node/dist/create.js'
import { createClient } from '../../benchmarks/native/clients.mjs'

const store = createRequire(new URL('../../packages/node/package.json', import.meta.url))(
  'memory-chunk-store'
)

async function nodePair(engine, size) {
  const payload = randomBytes(size)
  const meta = await promisify(createTorrent)(payload, {
    name: 'bench',
    pieceLength: 32768,
    announce: [],
    protocolVersion: 'v1',
  })
  const a = await createClient(engine)
  const b = await createClient(engine)
  try {
    const source = a.add(meta, { store })
    const dest = b.add(meta, { store })
    await Promise.all([once(source, 'ready'), once(dest, 'ready')])
    await new Promise((resolve, reject) =>
      source.load([[payload]], (err) => (err ? reject(err) : resolve()))
    )
    const done = once(dest, 'done')
    const before = process.cpuUsage()
    const start = performance.now()
    assert.equal(dest.addPeer('127.0.0.1:' + a.torrentPort), true)
    await done
    const elapsed = (performance.now() - start) / 1000
    const usage = process.cpuUsage(before)
    assert.ok(Buffer.from(await dest.files[0].arrayBuffer()).equals(payload))
    return { elapsed, cpu: (usage.system + usage.user) / 1e6 }
  } finally {
    await Promise.all([a, b].map((client) => promisify(client.destroy.bind(client))()))
  }
}

const size = 64 * 2 ** 20 + 17
const samples = { 'node TCP': [], 'webtorrent TCP': [] }
for (let i = 0; i < 4; ++i) {
  for (const engine of ['node', 'webtorrent']) {
    const node = await nodePair(engine, size)
    if (i > 0) samples[engine + ' TCP'].push(node)
  }
  for (const transport of ['TCP', 'WebRTC']) {
    for (const engine of ['blood', 'rust']) {
      const key = engine + ' ' + transport
      samples[key] ??= []
      const args = [join(import.meta.dirname, 'abi.py'), '--bench']
      if (transport === 'WebRTC') args.push('--webrtc')
      const result = execFileSync('python3', [...args, String(size)], {
        env: { ...process.env, ZT_ENGINE: engine },
        encoding: 'utf8',
        timeout: 60000,
      })
      if (i > 0) samples[key].push(JSON.parse(result))
    }
  }
}
for (const [name, runs] of Object.entries(samples)) {
  const median = (key) => runs.map((r) => r[key]).sort((a, b) => a - b)[1]
  console.log(
    name,
    'median of 3:',
    (size / 2 ** 20 / median('elapsed')).toFixed(1),
    'MiB/s,',
    ((median('cpu') * 1000 * 2 ** 20) / size).toFixed(3),
    'CPU ms/MiB (both peers)'
  )
}
