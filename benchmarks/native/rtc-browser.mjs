import assert from 'node:assert/strict'
import { execFile, spawn } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { once } from 'node:events'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { createServer } from 'node:http'
import { createRequire } from 'node:module'
import { networkInterfaces, tmpdir } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { promisify } from 'node:util'

import { createTorrent } from '../../packages/node/dist/create.js'
import { Server } from '../../packages/node/dist/tracker.js'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const host =
  process.env.ZT_RTC_HOST ??
  Object.values(networkInterfaces())
    .flat()
    .find((a) => a.family === 'IPv4' && !a.internal)?.address
assert(host, 'Set ZT_RTC_HOST to a local IPv4 address')
const downloadOnly = process.env.ZT_RTC_DOWNLOAD_ONLY === '1'
const uploadOnly = process.env.ZT_RTC_UPLOAD_ONLY === '1'
assert(!(downloadOnly && uploadOnly), 'Choose only one transfer direction')
const directions = ['download', 'upload'].filter((d) =>
  d === 'download' ? !uploadOnly : !downloadOnly
)
const controls = process.env.ZT_RTC_CONTROLS === '1'
const profileDir = process.env.ZT_RTC_PROFILE_DIR
if (profileDir) await mkdir(profileDir, { recursive: true })
const compare = process.env.ZT_RTC_COMPARE
if (compare) assert(['default', 'memory'].includes(compare) && !controls && !profileDir)
const previous = process.env.ZT_RTC_BASELINE_JS
  ? await readFile(process.env.ZT_RTC_BASELINE_JS)
  : null
const requireNode = createRequire(new URL('../../packages/node/package.json', import.meta.url))
const webtorrent = compare
  ? await readFile(requireNode.resolve('webtorrent/dist/webtorrent.min.js'))
  : null
const webtorrentVersion = compare ? requireNode('webtorrent/package.json').version : undefined
const endpoint = process.env.ZT_RTC_BROWSER_WS
const basePort = Number(process.env.ZT_RTC_PORT ?? 0)
const ssh = process.env.ZT_RTC_SSH
const remoteIP = process.env.ZT_RTC_REMOTE_IP
if (ssh) assert(endpoint && remoteIP && host === '127.0.0.1' && downloadOnly)
const policy = process.env.ZT_RTC_WINDOW ?? 'fixed'
assert(['adaptive', 'fixed', 'both'].includes(policy))
const policies = policy === 'both' ? ['fixed', 'adaptive'] : [policy]
const mib = Number(process.argv[2] ?? 32)
const runs = Number(process.argv[3] ?? 3)
const counts = (process.argv[4] ?? '1,2,4,8').split(',').map(Number)
assert(Number.isInteger(mib) && mib >= 1 && mib <= 128)
assert(Number.isInteger(runs) && runs >= 1)
assert(counts.every((n) => Number.isInteger(n) && n >= 1 && n <= 8))
const addedRttMs = Number(process.env.ZT_RTC_ADD_RTT_MS ?? 0)
const lossPct = Number(process.env.ZT_RTC_LOSS_PCT ?? 0)
assert(addedRttMs >= 0 && addedRttMs <= 2000 && lossPct >= 0 && lossPct <= 100)
assert(ssh || (!addedRttMs && !lossPct), 'Network simulation requires the SSH bridge')
const video = process.env.ZT_RTC_VIDEO
const seconds = Number(process.env.ZT_RTC_VIDEO_SECONDS)
if (video) assert(downloadOnly && seconds > 0 && seconds <= 45)
const payload = video ? await readFile(video) : randomBytes(mib * 2 ** 20 + 17)
assert(payload.length > 0 && payload.length <= 129 * 2 ** 20)
const digest = createHash('sha256').update(payload).digest('hex')
const meta = await promisify(createTorrent)(Buffer.from(payload), {
  name: 'file.bin',
  announce: [],
  pieceLength: 262144,
  protocolVersion: 'v1',
})
const bundle = await readFile(
  new URL('../../packages/browser/dist/z-torrent.min.js', import.meta.url)
)
const server = createServer((req, res) => {
  if (req.url === '/client.js')
    res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(bundle)
  else if (req.url === '/previous.js' && previous)
    res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(previous)
  else if (req.url === '/webtorrent.js' && webtorrent)
    res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(webtorrent)
  else if (req.url === '/payload') res.end(payload)
  else res.writeHead(200, { 'Content-Type': 'text/html' }).end('<!doctype html>')
})

// Chromium announces first. The Rust offer goes to Chromium, its answer to Rust.
function relayFilter(localPort, remotePort) {
  function redirect(description, address, port) {
    const lines = description.sdp.split('\r\n')
    const candidate = lines.find((line) => /^a=candidate:\S+ 1 udp /i.test(line))
    if (!candidate) return
    const fields = candidate.split(' ')
    fields[4] = address
    fields[5] = String(port)
    description.sdp = lines
      .filter((line) => !line.startsWith('a=candidate:') || line === candidate)
      .map((line) => (line === candidate ? fields.join(' ') : line))
      .join('\r\n')
  }
  return (_hash, request, done) => {
    for (const { offer } of request.offers ?? []) redirect(offer, remoteIP, remotePort)
    if (request.answer) redirect(request.answer, '127.0.0.1', localPort)
    done()
  }
}

async function trial(browser, peers, direction, round, windowPolicy, mode) {
  const profile = mode === 'profile'
  const dir = await mkdtemp(join(tmpdir(), 'zt-rtc-'))
  const trackers = []
  const abort = new AbortController()
  let page
  let worker
  let bridge
  let ports
  try {
    page = await browser.newPage()
    await writeFile(join(dir, 'payload'), payload)
    await writeFile(join(dir, 'meta'), meta)
    if (ssh) {
      bridge = spawn(
        'python3',
        [join(import.meta.dirname, 'rtc-bridge.py'), ssh, remoteIP, String(peers)],
        { stdio: ['pipe', 'pipe', 'inherit'], timeout: 95000 }
      )
      const lines = createInterface({ input: bridge.stdout })
      const reply = await lines[Symbol.asyncIterator]().next()
      if (reply.done) throw new Error('SSH bridge failed')
      ports = JSON.parse(reply.value)
    }
    const urls = []
    const starts = []
    for (let i = 0; i < peers; i++) {
      const tracker = new Server({
        http: false,
        udp: false,
        ws: true,
        stats: false,
        interval: 25000,
        filter: ports ? relayFilter(ports[0][i], ports[1][i]) : undefined,
      })
      tracker.listen(basePort ? basePort + i + 1 : 0, '127.0.0.1')
      await once(tracker, 'listening')
      trackers.push(tracker)
      urls.push('ws://127.0.0.1:' + tracker.http.address().port)
      starts.push(once(tracker, 'start'))
    }
    await page.goto('http://127.0.0.1:' + server.address().port)
    let capture
    if (profile) {
      const session = await page.context().newCDPSession(page)
      await session.send('Profiler.enable')
      await session.send('Profiler.setSamplingInterval', { interval: 500 })
      capture = once(session, 'Profiler.consoleProfileFinished')
    }
    await page.evaluate(
      async ({ urls, meta, direction, profile, mode, compare, playbackBps }) => {
        const Client =
          mode === 'webtorrent'
            ? (await import('/webtorrent.js')).default
            : mode === 'previous' || mode === 'immediate'
              ? (await import('/previous.js')).ZTorrent
              : (await import('/client.js')).ZTorrent
        const client = new Client({
          tracker: { rtcConfig: { iceServers: [] }, getAnnounceOpts: () => ({ numwant: 1 }) },
          dht: false,
          lsd: false,
          utPex: false,
          webSeeds: false,
        })
        if (mode === 'immediate') client.platform.idleCallback = null
        const source =
          direction === 'upload'
            ? new Uint8Array(await (await fetch('/payload')).arrayBuffer())
            : null
        // Benchmark control: keep verified pieces in RAM with the same async callback API.
        class RamStore {
          constructor(chunkLength) {
            this.chunkLength = chunkLength
          }
          pieces = new Map()
          put(index, bytes, cb) {
            this.pieces.set(index, bytes)
            queueMicrotask(cb)
          }
          get(index, opts, cb) {
            if (typeof opts === 'function') return this.get(index, {}, opts)
            const piece = this.pieces.get(index)
            const start = opts?.offset ?? 0
            queueMicrotask(() =>
              piece
                ? cb(null, piece.subarray(start, start + (opts?.length ?? piece.length)))
                : cb(new Error('Missing piece'))
            )
          }
          close(cb) {
            this.pieces.clear()
            queueMicrotask(cb)
          }
        }
        const torrent = client.add(
          Uint8Array.from(atob(meta), (c) => c.charCodeAt(0)),
          {
            announce: urls,
            playbackBps,
            store: mode === 'memory' || compare === 'memory' ? RamStore : undefined,
          }
        )
        async function play() {
          const video = document.createElement('video')
          video.muted = true
          document.body.append(video)
          const media = new MediaSource()
          const event = (target, name) =>
            new Promise((resolve) => target.addEventListener(name, resolve, { once: true }))
          const opened = event(media, 'sourceopen')
          video.src = URL.createObjectURL(media)
          await opened
          URL.revokeObjectURL(video.src)
          const buffer = media.addSourceBuffer('video/webm; codecs="vp8"')
          let started,
            waiting,
            stalls = 0,
            stalledMs = 0
          video.onwaiting = () => {
            if (started && !waiting) waiting = performance.now()
          }
          video.onplaying = () => {
            started ??= performance.now()
            if (waiting) {
              stalls++
              stalledMs += performance.now() - waiting
              waiting = undefined
            }
          }
          const ended = event(video, 'ended')
          const playing = video.play()
          const file = torrent.files[0]
          for await (const chunk of file) {
            const updated = event(buffer, 'updateend')
            buffer.appendBuffer(chunk)
            await updated
          }
          media.endOfStream()
          await Promise.all([playing, ended])
          const quality = video.getVideoPlaybackQuality()
          return {
            startup_ms: Math.round(started - window.first.time),
            stalls,
            stalled_ms: Math.round(stalledMs),
            seconds: video.currentTime,
            frames: quality.totalVideoFrames,
            dropped: quality.droppedVideoFrames,
          }
        }
        const gaps = []
        let animation, frames
        let previous
        function tick() {
          const now = performance.now()
          if (previous !== undefined) gaps.push(now - previous)
          previous = now
          animation = requestAnimationFrame(tick)
        }
        window.wires = []
        torrent.on('wire', (wire) => window.wires.push(wire))
        torrent.once('download', (n) => {
          if (profile) console.profile('torrent-download')
          window.first = { time: performance.now(), n }
          if (compare && !source) tick()
        })
        const playback = playbackBps
          ? new Promise((resolve, reject) => {
              torrent.once('ready', () => {
                document.addEventListener(
                  'error',
                  () => reject(new Error('Video decode failed')),
                  true
                )
                play().then(resolve, reject)
              })
              setTimeout(() => reject(new Error('Playback timeout')), 65000)
            })
          : undefined
        let playedAtCompletion
        const download = new Promise((resolve, reject) => {
          setTimeout(() => reject(new Error('Browser torrent timeout')), 75000)
          client.on('error', reject)
          torrent.on('error', reject)
          torrent.once('done', () => {
            const end = performance.now()
            if (playbackBps) playedAtCompletion = document.querySelector('video')?.currentTime ?? 0
            if (compare && !source) {
              cancelAnimationFrame(animation)
              gaps.push(end - previous)
              gaps.sort((a, b) => a - b)
              frames = {
                p95_ms: +gaps[Math.ceil(gaps.length * 0.95) - 1].toFixed(2),
                max_ms: +gaps.at(-1).toFixed(2),
                over_50ms: gaps.filter((g) => g > 50).length,
              }
            }
            if (profile) console.profileEnd('torrent-download')
            resolve(end)
          })
          if (source) torrent.once('ready', () => torrent.load([[source]]))
        })
        window.result = Promise.all([download, playback]).then(async ([end, playback]) => {
          const bytes = await torrent.files[0].arrayBuffer()
          const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
          return {
            frames,
            playback: playback && { ...playback, playedAtCompletion },
            hash: Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join(''),
            rate: source
              ? null
              : ((bytes.byteLength - window.first.n) * 1000) / (end - window.first.time) / 2 ** 20,
          }
        })
        if (source) await window.result
      },
      {
        urls,
        playbackBps: video ? Math.ceil(payload.length / seconds) : undefined,
        meta: Buffer.from(meta).toString('base64'),
        direction,
        profile,
        mode,
        compare,
      }
    )
    await Promise.race([
      Promise.all(starts),
      once(AbortSignal.timeout(15000), 'abort').then(() => {
        throw new Error('Tracker announce timeout')
      }),
    ])
    worker = promisify(execFile)(
      'python3',
      [join(import.meta.dirname, 'rtc-browser.py'), dir, host, direction, ...urls],
      {
        env: { ...process.env, ZT_RTC_BUILD: '1', ZT_RTC_WINDOW: windowPolicy },
        timeout: 70000,
        signal: abort.signal,
      }
    )
    const received = page
      .evaluate(() => window.result)
      .then((result) => {
        assert.equal(result.hash, digest)
        if (video) {
          assert(result.playback.frames > 0 && result.playback.startup_ms >= 0)
          assert(Math.abs(result.playback.seconds - seconds) < 0.25, 'Unexpected playback duration')
        }
        if (direction === 'download') worker.child.stdin.end('done\n')
        return result
      })
    const [result, { stdout }] = await Promise.all([received, worker])
    let profileFile
    if (capture) {
      const [event] = await Promise.race([
        capture,
        once(AbortSignal.timeout(5000), 'abort').then(() => {
          throw new Error('Missing CPU profile')
        }),
      ])
      assert.equal(event.title, 'torrent-download')
      assert(event.profile.samples?.length > 0)
      profileFile = join(profileDir, windowPolicy + '-' + peers + 'p-' + round + '.cpuprofile')
      await writeFile(profileFile, JSON.stringify(event.profile))
    }
    const wireBytes = await page.evaluate(
      (direction) =>
        window.wires.map((w) => (direction === 'download' ? w.downloaded : w.uploaded)),
      direction
    )
    const rate = result.rate ?? JSON.parse(stdout)
    assert(Number.isFinite(rate) && rate > 0)
    const invalid = wireBytes.length !== peers || wireBytes.some((n) => n === 0)
    if (invalid) {
      if (!controls && !compare && !previous)
        throw new Error('Expected ' + peers + ' active wires, got ' + JSON.stringify(wireBytes))
      process.exitCode = 1
    }
    const clientNames = {
      previous: 'zt-previous',
      indexeddb: 'zt',
      immediate: 'zt-immediate',
      webtorrent: 'webtorrent',
    }
    console.log(
      JSON.stringify({
        round,
        profileFile,
        error: invalid ? 'unexpected active peer count' : undefined,
        client: compare || previous ? clientNames[mode] : undefined,
        webtorrentVersion: mode === 'webtorrent' ? webtorrentVersion : undefined,
        store: compare,
        frames: result.frames,
        playback: result.playback,
        addedRttMs: addedRttMs || undefined,
        lossPct: lossPct || undefined,
        control: controls ? mode : undefined,
        windowPolicy,
        path: ssh ? 'ssh' : endpoint ? 'remote' : 'local',
        chromium: browser.version(),
        direction,
        peers,
        bytes: payload.length,
        mib_s: Number(rate.toFixed(2)),
        wireBytes,
        windows:
          direction === 'download' && windowPolicy === 'adaptive' ? JSON.parse(stdout) : undefined,
      })
    )
  } finally {
    bridge?.stdin.end()
    abort.abort()
    await worker?.catch(() => {})
    await page?.close()
    await Promise.all(trackers.map((t) => promisify(t.close.bind(t))()))
    await rm(dir, { recursive: true, force: true })
  }
}

const browser = endpoint
  ? await chromium.connect(endpoint)
  : await chromium.launch({ args: ['--disable-features=WebRtcHideLocalIpsWithMdns'] })
try {
  server.listen(basePort, '127.0.0.1')
  await once(server, 'listening')
  for (let round = 1; round <= runs; round++) {
    for (const n of counts) {
      for (const direction of directions) {
        for (const setting of policies) {
          const modes = ['indexeddb']
          if (compare) modes.push('webtorrent')
          if (direction === 'download') {
            if (previous) modes.push('previous', 'immediate')
            if (profileDir) modes.push('profile')
            if (controls) modes.push('memory')
          }
          modes.push(...modes.splice(0, (round - 1) % modes.length))
          for (const mode of modes) await trial(browser, n, direction, round, setting, mode)
        }
      }
    }
    counts.reverse()
    policies.reverse()
  }
} finally {
  server.close()
  await browser.close()
}
