import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { networkInterfaces } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'

import { Server } from '../../packages/node/dist/tracker.js'

import { relayFilter } from './rtc-relay.mjs'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const runs = Number(process.argv[2] ?? 3)
const profiles = (process.argv[3] ?? 'audio,1080p,4k').split(',')
const network = process.env.ZT_STREAM_NETWORK
const host = network
  ? '127.0.0.1'
  : (process.env.ZT_RTC_HOST ??
    Object.values(networkInterfaces())
      .flat()
      .find((a) => a.family === 'IPv4' && !a.internal)?.address)
const mbps = process.env.ZT_STREAM_MBPS ?? (network ? 0 : undefined)
assert(host && Number.isInteger(runs) && runs > 0)
assert(profiles.every((name) => ['audio', '1080p', '4k'].includes(name)))
const scripts = new Map([
  [
    '/client.js',
    await readFile(new URL('../../packages/browser/dist/z-torrent.min.js', import.meta.url)),
  ],
  ['/sw.js', await readFile(new URL('../../packages/browser/dist/sw.min.js', import.meta.url))],
])
const modes = ['client']
if (process.env.ZT_RTC_BASELINE_JS) {
  scripts.set('/baseline.js', await readFile(process.env.ZT_RTC_BASELINE_JS))
  modes.unshift('baseline')
}

async function playback({ magnet, bytes, seconds, profile, mode, network }) {
  const { ZTorrent } = await import('/' + mode + '.js')
  const registration = await navigator.serviceWorker.register('/sw.js')
  await navigator.serviceWorker.ready
  if (!navigator.serviceWorker.controller)
    await new Promise((resolve) =>
      navigator.serviceWorker.addEventListener('controllerchange', resolve, { once: true })
    )
  const client = new ZTorrent({
    tracker: { rtcConfig: { iceServers: [] }, getAnnounceOpts: () => ({ numwant: 1 }) },
    dht: false,
    lsd: false,
    utPex: false,
    webSeeds: false,
  })
  client.createServer({ controller: registration })
  const video = profile !== 'audio'
  const media = document.createElement(video ? 'video' : 'audio')
  media.muted = true
  document.body.append(media)
  const target = seconds * 0.75
  const stats = { stalls: 0, stalled_ms: 0 }
  const start = performance.now()
  const elapsed = () => Math.round(performance.now() - start)
  const torrent = client.add(magnet, { deselect: true, playbackBps: Math.ceil(bytes / seconds) })
  return new Promise((resolve, reject) => {
    let waiting,
      seeking,
      playing = false
    const timer = setTimeout(() => {
      if (!network) return reject(new Error('Playback timeout ' + JSON.stringify(stats)))
      if (waiting !== undefined) stats.stalled_ms += elapsed() - waiting
      resolve({ ...stats, status: 'timeout', elapsed_ms: elapsed(), received: torrent.received })
    }, 60000)
    client.on('error', reject)
    torrent.on('error', reject)
    torrent.once('wire', () => (stats.wire_ms = elapsed()))
    torrent.once('metadata', () => (stats.metadata_ms = elapsed()))
    torrent.once('verified', () => (stats.verified_ms = elapsed()))
    torrent.once('ready', () => {
      stats.ready_ms = elapsed()
      const file = torrent.files[0]
      if (file.length !== bytes || torrent.version !== 'v2')
        return reject(new Error('Wrong torrent'))
      file.streamTo(media)
      media.play().catch(reject)
    })
    media.onerror = () => reject(new Error(media.error.message))
    function presented(time) {
      if (seeking !== undefined) {
        if (time < target - 0.05) return
        stats.seek_ms = elapsed() - seeking
        seeking = undefined
      } else if (stats.start_ms === undefined) {
        stats.start_ms = elapsed()
        stats.start_bytes = torrent.received
        stats.complete_at_start = torrent.done
      }
    }
    function frame(_, info) {
      presented(info.mediaTime)
      if (seeking !== undefined) media.requestVideoFrameCallback(frame)
    }
    if (video) media.requestVideoFrameCallback(frame)
    media.onwaiting = () => {
      if (playing && seeking === undefined) waiting ??= elapsed()
    }
    media.onplaying = () => {
      playing = true
      if (!video) presented(media.currentTime)
      if (waiting !== undefined) {
        stats.stalls++
        stats.stalled_ms += elapsed() - waiting
        waiting = undefined
      }
    }
    media.ontimeupdate = () => {
      if (stats.start_ms === undefined || seeking !== undefined || waiting !== undefined) return
      if (stats.seek_ms === undefined && media.currentTime >= 2) {
        stats.seek_buffered = Array.from(
          { length: media.buffered.length },
          (_, i) => media.buffered.start(i) <= target && target < media.buffered.end(i)
        ).some(Boolean)
        playing = false
        seeking = elapsed()
        media.currentTime = target
        if (video) media.requestVideoFrameCallback(frame)
      } else if (stats.seek_ms !== undefined && media.currentTime >= target + 2) {
        if (video) {
          const quality = media.getVideoPlaybackQuality()
          stats.frames = quality.totalVideoFrames
          stats.dropped = quality.droppedVideoFrames
        }
        stats.received = torrent.received
        clearTimeout(timer)
        resolve(stats)
      }
    }
  })
}

async function benchmark(browser, profile) {
  const cap = Number(mbps ?? { audio: 0.32, '1080p': 12, '4k': 96 }[profile]) * 125000
  assert(Number.isSafeInteger(cap) && cap >= 0 && cap <= 0xffffffff)
  let redirect
  const tracker = new Server({
    http: false,
    udp: false,
    ws: true,
    stats: false,
    filter: network
      ? (hash, request, done) => (redirect ? redirect(hash, request, done) : done())
      : undefined,
  })
  tracker.http.prependListener('request', (req, res) => {
    if (scripts.has(req.url))
      res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(scripts.get(req.url))
    else if (req.url === '/')
      res.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html>')
    else res.writeHead(404).end()
  })
  tracker.listen(0, '127.0.0.1')
  await once(tracker, 'listening')
  const address = '127.0.0.1:' + tracker.http.address().port
  let announced = once(tracker, 'start', { signal: AbortSignal.timeout(60000) })
  const seed = spawn(
    'python3',
    [join(import.meta.dirname, 'stream-seed.py'), profile, 'ws://' + address, host, String(cap)],
    {
      env: { ...process.env, ZT_RTC_BUILD: '1' },
      stdio: ['pipe', 'pipe', 'inherit'],
    }
  )
  const closed = once(seed, 'close')
  try {
    const lines = createInterface({ input: seed.stdout })[Symbol.asyncIterator]()
    async function readSeed() {
      const { value, done } = await lines.next()
      assert(!done, 'Seeder exited unexpectedly')
      return JSON.parse(value)
    }
    for (let round = 1; round <= runs; round++) {
      for (const mode of modes) {
        // Start a fresh session so a previous connection cannot hold an upload slot.
        if (round !== 1 || mode !== modes[0]) {
          announced = once(tracker, 'start', { signal: AbortSignal.timeout(60000) })
          redirect = undefined
          seed.stdin.write(`next ${round}\n`)
        }
        const [fixture] = await Promise.all([readSeed(), announced])
        if (network) redirect = relayFilter(fixture.ports[1], fixture.ports[0], host)
        const page = await browser.newPage()
        try {
          await page.goto('http://' + address)
          const result = await page.evaluate(playback, { ...fixture, profile, mode, network })
          if (network) {
            result.status ??= 'ok'
            seed.stdin.write('stats\n')
            result.network = await readSeed()
            assert.equal(result.network.profile, network)
            assert(
              result.network.down.delivered_bytes >= result.received,
              'Traffic bypassed LTE relay'
            )
          }
          if (result.status !== 'timeout') {
            assert(
              result.verified_ms <= result.start_ms && result.seek_ms >= 0 && result.received > 0
            )
            if (profile !== 'audio') assert(result.frames > 0)
          }
          console.log(
            JSON.stringify({
              profile,
              mode,
              round,
              bytes: fixture.bytes,
              piece: fixture.piece,
              upload_bps: cap,
              ...result,
            })
          )
        } finally {
          await page.close()
        }
      }
      modes.reverse()
    }
  } finally {
    seed.stdin.end()
    tracker.close()
    await closed
  }
  assert.equal(seed.exitCode, 0)
}
const browser = await chromium.launch({ args: ['--disable-features=WebRtcHideLocalIpsWithMdns'] })
try {
  for (const profile of profiles) await benchmark(browser, profile)
} finally {
  await browser.close()
}
