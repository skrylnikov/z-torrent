import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:https'
import { createRequire } from 'node:module'
import { networkInterfaces, tmpdir } from 'node:os'
import { join } from 'node:path'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/node/dist/create.js'
import { ZTorrent } from '../../packages/node/dist/index.js'
import { parse } from '../../packages/core/dist/parse.js'
import { Server } from '../../packages/node/dist/tracker.js'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const store = createRequire(new URL('../../packages/node/package.json', import.meta.url))(
  'memory-chunk-store'
)
const clientOptions = {
  dht: false,
  tracker: false,
  lsd: false,
  natUpnp: false,
  natPmp: false,
  utp: false,
  utPex: false,
  webSeeds: false,
  secure: false,
}
// Include a short final piece and reach the Rust adaptation threshold in each version.
const session = process.env.ZT_SESSION_RTC === '1'
if (session && process.env.ZT_RTC_BUILD === '1' && !process.env.ZT_RTC_HOST) {
  const local = Object.values(networkInterfaces())
    .flat()
    .find((a) => a.family === 'IPv4' && !a.internal)
  if (!local) throw new Error('Set ZT_RTC_HOST to a local IPv4 address reachable by Chromium')
  process.env.ZT_RTC_HOST = local.address
}
const benchMiB = session ? Number(process.env.ZT_RTC_MIB ?? 0) : 0
assert(Number.isInteger(benchMiB) && benchMiB >= 0 && benchMiB <= 128)
const turn = session && Number(process.env.ZT_TEST_TURN_PORT)
const tls = session &&
  process.env.ZT_TEST_WSS_CERT && {
    key: await readFile(process.env.ZT_TEST_WSS_KEY),
    cert: await readFile(process.env.ZT_TEST_WSS_CERT),
  }
const payload = randomBytes(
  (session ? benchMiB || 3 : process.env.ZT_ENGINE === 'rust' ? 8 : 1) * 2 ** 20 + 17
)
const digest = createHash('sha256').update(payload).digest('hex')
const dir = await mkdtemp(join(tmpdir(), 'zt-native-'))

async function metadata(announce, version) {
  const magnet = version === 'magnet'
  console.log(announce.length ? 'Chromium / WebRTC' : 'Node / TCP', version)
  const torrent = await promisify(createTorrent)(Buffer.from(payload), {
    name: 'file.bin',
    info: magnet ? { source: 'x'.repeat(32768) } : {},
    announce,
    pieceLength: benchMiB ? 262144 : 32768,
    protocolVersion: magnet ? 'v1' : version,
  })
  await writeFile(join(dir, 'meta.torrent'), torrent)
  return Buffer.from(torrent)
}

async function native(mode, endpoint, role = 'connect') {
  const args = [join(import.meta.dirname, 'peer.py'), mode, String(endpoint), dir, role]
  const { stdout } = await promisify(execFile)('python3', args, { timeout: 24000 })
  const [timing, hash] = stdout.split('\n')
  if (mode === 'download') assert.equal(hash, digest)
  console.log('  native', role, timing)
}

async function tcp(mode, version) {
  const magnet = version === 'magnet'
  const client = new ZTorrent(clientOptions)
  try {
    const meta = await metadata([], version)
    const torrent = client.add(magnet ? parse.toMagnetURI(await parse.decode(meta)) : meta, {
      store,
    })
    await once(torrent, magnet ? 'infoHash' : 'ready')
    if (mode === 'download') {
      await new Promise((resolve, reject) =>
        torrent.load([[payload]], (err) => (err ? reject(err) : resolve()))
      )
      await native(mode, client.torrentPort)
    } else {
      const done = once(torrent, 'done').then(async () => {
        assert.deepEqual(Buffer.from(await torrent.files[0].arrayBuffer()), payload)
        await promisify(client.destroy.bind(client))()
      })
      await Promise.all([done, native(mode, client.torrentPort)])
    }
  } finally {
    if (!client.destroyed) await promisify(client.destroy.bind(client))()
  }
}

async function managed(mode, meta, magnet) {
  const tcp = !benchMiB && mode === 'download' && !magnet ? new ZTorrent(clientOptions) : null
  try {
    if (tcp) {
      const torrent = tcp.add(meta, { store })
      await once(torrent, 'ready')
      await torrent.load([[payload]])
    }
    const args = [
      join(import.meta.dirname, 'webrtc.py'),
      dir,
      mode,
      magnet ?? '',
      String(tcp?.torrentPort ?? 0),
    ]
    const { stdout } = await promisify(execFile)('python3', args, { timeout: 26000 })
    console.log('  Rust session', mode, stdout.trim())
  } finally {
    if (tcp) await promisify(tcp.destroy.bind(tcp))()
  }
}

async function webrtc(browser, mode, version, first = false) {
  const magnet = version === 'magnet' || (session && version !== 'v1')
  const tracker = new Server({
    http: false,
    udp: false,
    ws: true,
    stats: false,
    interval: session ? 25000 : undefined,
  })
  const bundle = await readFile(
    new URL('../../packages/browser/dist/z-torrent.min.js', import.meta.url)
  )
  tracker.http.prependListener('request', (req, res) => {
    if (req.url === '/client.js')
      res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(bundle)
    else res.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html>')
  })
  tracker.listen(0, '127.0.0.1')
  await once(tracker, 'listening')
  const port = tracker.http.address().port
  const ws = 'ws://127.0.0.1:' + port
  // Keep the browser on the local WS endpoint. Rust can exercise TLS against
  // the same swarm using a test certificate trusted by its OpenSSL process.
  const secure = tls && createServer(tls)
  if (secure) {
    secure.on('upgrade', (req, socket, head) => {
      tracker.ws.handleUpgrade(req, socket, head, (connection) =>
        tracker.ws.emit('connection', connection, req)
      )
    })
    secure.listen(0, '127.0.0.1')
    await once(secure, 'listening')
  }
  const page = await browser.newPage()
  page.on('console', (msg) => console.log(mode, msg.text()))
  page.on('pageerror', console.error)
  try {
    await page.goto('http://127.0.0.1:' + port)
    const started = once(tracker, 'start', { signal: AbortSignal.timeout(12000) })
    const meta = await metadata([ws], version)
    const uri = magnet ? parse.toMagnetURI(await parse.decode(meta)) : null
    const nativeMeta = secure
      ? await metadata(['wss://127.0.0.1:' + secure.address().port], version)
      : meta
    const nativeUri = secure && magnet ? parse.toMagnetURI(await parse.decode(nativeMeta)) : uri
    const launch = () =>
      session
        ? managed(mode, nativeMeta, nativeUri)
        : native(mode, ws, first ? 'accept' : 'connect')
    const waiting = first ? launch() : null
    if (waiting) await Promise.race([started, waiting])
    if (session && first) {
      // Only Rust is running. Drop its tracker socket, then wait for a periodic announce.
      const [id, request] = await started
      if (turn) assert.match(request.offers[0].offer.sdp, / typ relay /)
      const reconnected = once(tracker, 'start', { signal: AbortSignal.timeout(6000) })
      request.socket.terminate()
      assert.equal((await reconnected)[0], id)
      const update = await once(tracker, 'update', { signal: AbortSignal.timeout(8000) })
      assert.equal(update[0], id)
      assert.equal(update[1].left, 0)
      console.log('  tracker reconnect and reannounce passed')
    }
    await page.evaluate(
      async ({ meta, source, uri, turn }) => {
        const { ZTorrent } = await import('/client.js')
        const decode = (str) => Uint8Array.from(atob(str), (c) => c.charCodeAt(0))
        const rtcConfig = turn
          ? {
              iceServers: [
                { urls: 'turn:127.0.0.1:' + turn, username: 'test', credential: 'local' },
              ],
              iceTransportPolicy: 'relay',
            }
          : { iceServers: [] }
        const client = new ZTorrent({
          tracker: { rtcConfig, getAnnounceOpts: () => ({ numwant: 1 }) },
          dht: false,
          lsd: false,
          utPex: false,
          webSeeds: false,
        })
        const torrent = client.add(uri ?? decode(meta))
        window.client = client
        torrent.once('download', () => {
          window.firstData = performance.now()
        })
        torrent.on('warning', (e) => console.log(e.message))
        window.result = new Promise((resolve, reject) => {
          client.on('error', reject)
          torrent.on('error', reject)
          torrent.once('done', async () => {
            window.finishedAt = performance.now()
            const data = await torrent.files[0].arrayBuffer()
            const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', data))
            resolve(Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join(''))
          })
          if (source) torrent.once('ready', () => torrent.load([[decode(source)]]))
        })
        if (source) await window.result
      },
      {
        turn,
        uri: mode === 'seed' ? uri : null,
        meta: meta.toString('base64'),
        source: mode === 'download' ? payload.toString('base64') : null,
      }
    )
    await started
    const received = page
      .evaluate(() => window.result)
      .then(async (hash) => {
        assert.equal(hash, digest)
        if (benchMiB && mode === 'seed') {
          const seconds = await page.evaluate(() => (window.finishedAt - window.firstData) / 1000)
          assert(seconds > 0)
          console.log('  Chromium verified MiB/s', (benchMiB / seconds).toFixed(2))
        }
        if (mode === 'seed')
          await page.evaluate(
            () => new Promise((resolve) => window.client.destroy(() => resolve()))
          )
      })
    await Promise.all([received, waiting ?? launch()])
  } finally {
    if (secure) secure.close()
    await page.close()
    await promisify(tracker.close.bind(tracker))()
  }
}

try {
  await writeFile(join(dir, 'payload'), payload)
  if (!session) {
    for (const version of ['v1', 'v2', 'hybrid']) {
      await tcp('download', version)
      await tcp('seed', version)
    }
    await tcp('seed', 'magnet')
  }
  const browser = await chromium.launch({ args: ['--disable-features=WebRtcHideLocalIpsWithMdns'] })
  try {
    if (benchMiB) {
      await webrtc(browser, 'seed', 'v1')
      await webrtc(browser, 'download', 'v1')
    } else if (session) {
      await webrtc(browser, 'download', 'v1')
      await webrtc(browser, 'download', 'magnet')
      await webrtc(browser, 'seed', 'magnet', true)
      for (const version of ['v2', 'hybrid']) {
        await webrtc(browser, 'download', version)
        await webrtc(browser, 'seed', version)
      }
    } else {
      for (const version of ['v1', 'v2', 'hybrid']) {
        await webrtc(browser, 'download', version)
        await webrtc(browser, 'seed', version)
      }
      await webrtc(browser, 'seed', 'magnet')
      await webrtc(browser, 'seed', 'magnet', true)
    }
  } finally {
    await browser.close()
  }
} finally {
  await rm(dir, { recursive: true, force: true })
}
