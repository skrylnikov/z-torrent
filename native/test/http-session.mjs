import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/create/dist/index.js'
import { ZTorrent } from '../../packages/node/dist/index.js'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const store = createRequire(new URL('../../packages/node/package.json', import.meta.url))(
  'memory-chunk-store'
)
const options = {
  dht: false,
  tracker: false,
  lsd: false,
  natUpnp: false,
  natPmp: false,
  utp: false,
  utPex: false,
  secure: false,
}

async function browserCopy(browser, origin, mirror, raw, data) {
  const page = await browser.newPage()
  page.on('console', (msg) => {
    if (msg.type() === 'error') console.error(msg.text())
  })
  try {
    await page.goto(origin + '/player')
    const digest = await page.evaluate(
      async ({ meta, mirror }) => {
        const { ZTorrent } = await import('/client.js')
        const client = new ZTorrent({ tracker: false, dht: false, lsd: false, utPex: false })
        const torrent = client.add(
          Uint8Array.from(atob(meta), (c) => c.charCodeAt(0)),
          {
            urlList: [mirror],
          }
        )
        await new Promise((resolve, reject) => {
          client.on('error', reject)
          torrent.on('error', reject)
          torrent.once('done', resolve)
          setTimeout(() => reject(new Error('Browser Web Seed timeout')), 8000)
        })
        const bytes = await torrent.files[0].arrayBuffer()
        const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
        return Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join('')
      },
      { meta: Buffer.from(raw).toString('base64'), mirror }
    )
    assert.equal(digest, createHash('sha256').update(data).digest('hex'))
  } finally {
    await page.close()
  }
}

async function relay(browser, origin, protocolVersion) {
  const root = await mkdtemp(join(tmpdir(), 'zt-http-'))
  const source = new ZTorrent(options)
  const target = new ZTorrent(options)
  const data = randomBytes(32768 * 7 + 37)
  const meta = { announce: [], name: 'music #1 %.mp4', pieceLength: 32768, protocolVersion }
  let peer
  let exit
  try {
    const raw = await promisify(createTorrent)(Buffer.from(data), meta)
    const torrent = source.add(raw, { store })
    await once(torrent, 'ready')
    await torrent.load([[data]])
    const server = source.createServer()
    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
    const path = torrent.files[0].streamURL
    const url = 'http://127.0.0.1:' + server.address().port + path
    const seeded = await promisify(createTorrent)(Buffer.from(data), { ...meta, urlList: [url] })
    await writeFile(join(root, 'media.torrent'), seeded)
    peer = spawn('python3', [join(import.meta.dirname, 'http_session.py'), root, origin], {
      stdio: ['pipe', 'pipe', 'inherit'],
      timeout: 26000,
    })
    exit = once(peer, 'close')
    const lines = createInterface({ input: peer.stdout })
    const [line] = await Promise.race([
      once(lines, 'line'),
      exit.then(() => {
        throw new Error('Rust HTTP relay exited before serving')
      }),
    ])
    const mirror = JSON.parse(line).url
    assert.equal(new URL(mirror).pathname, path)
    const copy = target.add(raw, { store, urlList: [mirror] })
    await once(copy, 'done', { signal: AbortSignal.timeout(8000) })
    assert.deepEqual(Buffer.from(await copy.files[0].arrayBuffer()), data)
    await browserCopy(browser, origin, mirror, raw, data)
    console.log(
      protocolVersion,
      'Node HTTP server → Rust Web Seed → Node and Chromium Web Seeds passed'
    )
  } finally {
    peer?.stdin.end()
    await Promise.all([source, target].map((c) => promisify(c.destroy.bind(c))()))
    if (exit) await exit
    await rm(root, { recursive: true, force: true })
  }
}

const bundle = await readFile(
  new URL('../../packages/browser/dist/z-torrent.min.js', import.meta.url)
)
const player = createServer((req, res) => {
  if (req.url === '/client.js')
    res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(bundle)
  else res.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html>')
})
const browser = await chromium.launch()
try {
  player.listen(0, '127.0.0.1')
  await once(player, 'listening')
  const origin = 'http://127.0.0.1:' + player.address().port
  for (const version of ['v1', 'v2', 'hybrid']) await relay(browser, origin, version)
} finally {
  await browser.close()
  player.close()
}
