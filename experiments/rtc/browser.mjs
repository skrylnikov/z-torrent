import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createRequire } from 'node:module'
import { networkInterfaces } from 'node:os'
import { join } from 'node:path'
import { createInterface } from 'node:readline'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const mib = Number(process.argv[2] ?? 32)
const rounds = Number(process.argv[3] ?? 3)
const frame = Number(process.argv[4] ?? 16384)
const deferred = process.env.ZT_DEFER_VERIFY === '1'
const high = Number(process.env.ZT_SEND_BUFFER ?? 524288)
if (
  !Number.isInteger(mib) ||
  mib < 1 ||
  mib > 512 ||
  !Number.isInteger(rounds) ||
  rounds < 1 ||
  !Number.isInteger(frame) ||
  frame < 1024 ||
  frame > 65536 ||
  !Number.isInteger(high) ||
  high < 1
)
  throw new RangeError(
    'Expected 1–512 MiB, positive rounds, 1024–65536 bytes per message and positive ZT_SEND_BUFFER'
  )
const counts = (process.env.ZT_RTC_PEERS ?? '1').split(',').map(Number)
const grouped = process.env.ZT_RTC_PEERS !== undefined
if (
  grouped &&
  (process.argv[5] !== 'rtc' ||
    mib > 128 ||
    !counts.every((n) => Number.isInteger(n) && n >= 1 && n <= 8))
)
  throw new RangeError('ZT_RTC_PEERS requires rtc, up to 128 MiB and 1–8 peers')
const shared = process.env.ZT_RTC_SHARED_WINDOW === '1'
if (shared && !grouped) throw new Error('Set ZT_RTC_PEERS to use a shared Rust send window')
const browser = await chromium.launch({
  args: ['--disable-features=WebRtcHideLocalIpsWithMdns', '--allow-loopback-in-peer-connection'],
})

async function trial(backend, mode, peers) {
  const page = await browser.newPage()
  try {
    return await transfer(page, backend, mode, peers)
  } finally {
    await page.close()
  }
}

async function transfer(page, backend, mode, peers) {
  page.on('console', (msg) => console.error(msg.text()))
  const offers = await page.evaluate(
    async ({ mib, frame, mode, high, deferred, peers }) => {
      const data = new Uint8Array(mib * 1048576 + 17)
      const words = new BigUint64Array(data.buffer, 0, Math.floor(data.length / 8))
      for (let i = 0; i < words.length; i++) words[i] = BigInt(i) * 0x9e3779b97f4a7c15n
      data[data.length - 1] = Number((BigInt(words.length) * 0x9e3779b97f4a7c15n) & 255n)
      let first, skip, end
      let verifyMs = 0
      const copy = deferred && mode === 'send' ? new Uint8Array(data.length) : null
      function verify(bytes, at) {
        const start = performance.now()
        for (let i = 0; i < bytes.length; i++)
          if (data[at + i] !== bytes[i]) throw new Error('mismatch at ' + (at + i))
        verifyMs += performance.now() - start
      }
      window.pcs = Array.from({ length: peers }, () => new RTCPeerConnection({ iceServers: [] }))
      const results = window.pcs.map((pc, index) => {
        const channel = pc.createDataChannel('ztorrent', { ordered: true })
        channel.binaryType = 'arraybuffer'
        channel.onerror = (e) =>
          console.error(e.error?.message, e.error?.sctpCauseCode, channel.bufferedAmount)
        const chunk = Math.floor(data.length / peers)
        const base = index * chunk
        const length = index + 1 === peers ? data.length - base : chunk
        return new Promise((resolve, reject) => {
          let offset = 0
          if (mode === 'receive') {
            channel.bufferedAmountLowThreshold = high / 2
            const fill = () => {
              while (channel.bufferedAmount <= high && offset < data.length) {
                const msg = data.subarray(offset, offset + frame)
                channel.send(msg)
                offset += msg.length
              }
              if (offset === data.length) resolve(null)
            }
            channel.onopen = fill
            channel.onbufferedamountlow = fill
          } else {
            channel.onmessage = ({ data: message }) => {
              try {
                const bytes = new Uint8Array(message)
                if (!bytes.length || offset + bytes.length > length)
                  throw new Error('invalid length')
                if (copy) copy.set(bytes, base + offset)
                else verify(bytes, base + offset)
                offset += bytes.length
                if (first === undefined) {
                  first = performance.now()
                  skip = offset
                }
                if (offset === length) {
                  end = performance.now()
                  resolve({ channel, offset, finishedMs: end - first })
                }
              } catch (err) {
                reject(err)
              }
            }
          }
        })
      })
      window.result = Promise.all(results).then((rows) => {
        if (mode === 'receive') return null
        if (copy) verify(copy, 0)
        for (const row of rows) row.channel.send(new Uint8Array([1]))
        return {
          bytes: data.length,
          verifyMs,
          mib_s: ((data.length - skip) * 1000) / (end - first) / 1048576,
          wireBytes: rows.map((r) => r.offset),
          finishedMs: rows.map((r) => r.finishedMs),
        }
      })
      return Promise.all(
        window.pcs.map(async (pc) => {
          const gathered = new Promise((resolve) => {
            pc.onicecandidate = (e) => {
              if (!e.candidate) resolve()
            }
          })
          await pc.setLocalDescription(await pc.createOffer())
          await gathered
          return pc.localDescription.sdp
        })
      )
    },
    { mib, frame, mode, high, deferred, peers }
  )
  const addresses = new Set(
    Object.values(networkInterfaces())
      .flat()
      .filter((a) => a.family === 'IPv4')
      .map((a) => a.address)
  )
  const candidate = offers[0]
    .split('\r\n')
    .find(
      (l) =>
        l.startsWith('a=candidate:') &&
        l.split(' ')[2].toLowerCase() === 'udp' &&
        addresses.has(l.split(' ')[4])
    )
  if (!candidate) throw new Error('Chromium needs a local IPv4 host candidate')
  const ip = candidate.split(' ')[4]
  const ipv4Offers = offers.map((offer) => {
    const ipv4Offer = offer
      .split('\r\n')
      .filter(
        (l) =>
          !l.startsWith('a=candidate:') ||
          (l.split(' ')[2].toLowerCase() === 'udp' && l.split(' ')[4] === ip)
      )
      .join('\r\n')
    if (!ipv4Offer.includes('a=candidate:')) throw new Error('No common IPv4 interface')
    return Buffer.from(ipv4Offer).toString('base64')
  })
  const rustHigh = Math.floor(524288 / (shared ? peers : 1))
  const child = spawn(
    join(import.meta.dirname, 'target/release/zt-rtc-compare'),
    [
      backend,
      String(mib),
      String(frame),
      mode,
      ip,
      ...(grouped ? [String(peers), String(rustHigh)] : []),
    ],
    { stdio: ['pipe', 'pipe', 'pipe'], timeout: 25000 }
  )
  let detail = ''
  child.stderr.setEncoding('utf8')
  child.stderr.on('data', (chunk) => {
    process.stderr.write(chunk)
    detail = (detail + chunk).slice(-4096)
  })
  const exit = once(child, 'close')
  try {
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
    child.stdin.end(ipv4Offers.join('\n') + '\n')
    const answers = []
    for (let i = 0; i < peers; i++) {
      const answer = (await lines.next()).value
      if (!answer) throw new Error('no SDP answer')
      answers.push(Buffer.from(answer, 'base64').toString())
    }
    const started = performance.now()
    const result = page.evaluate(async (answers) => {
      await Promise.all(
        window.pcs.map((pc, i) => pc.setRemoteDescription({ type: 'answer', sdp: answers[i] }))
      )
      return window.result
    }, answers)
    const [row] = await Promise.all([
      result,
      exit.then(([code]) => {
        if (code !== 0)
          throw new Error('peer failed ' + code, { cause: detail.match(/^Error: read .+$/m)?.[0] })
      }),
    ])
    let measured = row
    if (!row) {
      const samples = []
      for (let i = 0; i < peers; i++) samples.push(JSON.parse((await lines.next()).value))
      const size = mib * 1048576 + 17
      if (samples.some((r) => r.bytes !== size)) throw new Error('incomplete transfer')
      const start = Math.min(...samples.map((r) => r.startup_ms))
      const end = Math.max(...samples.map((r) => r.startup_ms + 1000 * r.active_s))
      measured = {
        bytes: size * peers,
        mib_s: grouped
          ? ((size * peers - frame) * 1000) / (end - start) / 1048576
          : samples[0].mib_s,
        wireBytes: samples.map((r) => r.bytes),
        finishedMs: samples.map((r) => r.startup_ms + 1000 * r.active_s - start),
      }
    }
    if (!Number.isFinite(measured.mib_s) || measured.mib_s <= 0) throw new Error('invalid rate')
    return {
      backend,
      mode,
      frame,
      bytes: measured.bytes,
      ...(grouped
        ? {
            peers,
            rustHigh,
            wireBytes: measured.wireBytes,
            finishedMs: measured.finishedMs,
            direction: mode === 'send' ? 'download' : 'upload',
          }
        : {}),
      mib_s: measured.mib_s,
      verify_ms: measured.verifyMs,
      total_ms: performance.now() - started,
    }
  } finally {
    if (child.exitCode === null) child.kill()
  }
}
try {
  const order = process.argv[5] ? [process.argv[5]] : ['ldc', 'str0m', 'rtc']
  for (let i = 0; i < rounds; i++) {
    for (const peers of counts) {
      for (const mode of process.argv[6] ? [process.argv[6]] : ['send', 'receive']) {
        for (const backend of order) {
          const info = {
            deferred,
            trial: i + 1,
            chromium: browser.version(),
            backend,
            mode,
            frame,
            high,
          }
          try {
            console.log(JSON.stringify({ ...info, ...(await trial(backend, mode, peers)) }))
          } catch (err) {
            console.error(backend, mode, err)
            console.log(JSON.stringify({ ...info, error: err.message, detail: err.cause }))
            process.exitCode = 1
          }
        }
      }
    }
    counts.reverse()
    order.push(order.shift())
  }
} finally {
  await browser.close()
}
