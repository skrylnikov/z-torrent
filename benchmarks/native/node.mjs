import { once } from 'node:events'
import { createReadStream, createWriteStream } from 'node:fs'
import { readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { pipeline } from 'node:stream/promises'
import { promisify } from 'node:util'

import { createClient } from './clients.mjs'

const [, , source, path, port] = process.argv
const native = process.env.ZT_ENGINE === 'node-rust'
const client = await createClient(process.env.ZT_ENGINE, path)
if (native && !client.ready) await once(client, 'ready')
const stream = Number(port) !== 0 && process.env.ZT_ENGINE === 'node-stream'
const memory = process.env.ZT_BENCH_RAM === '1'

function cpuSeconds(start) {
  const { user, system } = process.cpuUsage(start)
  return (user + system) / 1e6
}

// Apply each rate to an equal share of the payload. Zero removes the cap.
function paceSeed(torrent, schedule) {
  const rates = schedule.split(',').map(Number)
  if (rates.some((rate) => !Number.isSafeInteger(rate) || rate < 0)) {
    throw new Error('Expected nonnegative integer upload rates in MiB/s')
  }
  const apply = (rate) => client.throttleUpload(rate ? rate * 2 ** 20 : -1)
  let phase = 0
  apply(rates[phase])
  if (rates.length > 1) {
    torrent.on('upload', () => {
      const next = Math.min(
        rates.length - 1,
        Math.floor((torrent.uploaded / torrent.length) * rates.length)
      )
      if (next !== phase) {
        phase = next
        apply(rates[phase])
      }
    })
  }
}

// Stress the receiver's frame assembly independently of the OS socket read size.
function fragmentReads(wire) {
  const write = wire._write.bind(wire)
  wire._write = (data, done) => {
    if (wire._parser !== wire._onMessageLength && wire._parser !== wire._onMessage) {
      return write(data, done)
    }
    let offset = 0
    function next(err) {
      if (err || offset >= data.length) return done(err)
      const fragment = data.subarray(offset, offset + 1024)
      offset += fragment.length
      write(fragment, next)
    }
    next()
  }
}

try {
  const opts = { path, ...(stream && { deselect: true }) }
  if (memory) {
    const requireNode = createRequire(new URL('../../packages/node/package.json', import.meta.url))
    opts.store = requireNode('memory-chunk-store')
  }
  const metainfo = await readFile(source)
  const setupCpu = process.cpuUsage()
  const setupStart = performance.now()
  const peer = '127.0.0.1:' + port
  if (native) Object.assign(opts, Number(port) === 0 ? { overwrite: true } : { peers: [peer] })
  const torrent = client.add(metainfo, opts)
  const ready = once(torrent, 'ready')
  const done = once(torrent, 'done')
  await ready
  if (Number(port) === 0) {
    if (memory) {
      const input = createReadStream(join(path, 'bench'), { highWaterMark: torrent.pieceLength })
      await new Promise((resolve, reject) =>
        torrent.load(input, (err) => (err ? reject(err) : resolve()))
      )
    }
    await done
    if (process.env.ZT_BENCH_UPLOAD_MIB) paceSeed(torrent, process.env.ZT_BENCH_UPLOAD_MIB)
    const setup = (performance.now() - setupStart) / 1000
    const setupSeconds = cpuSeconds(setupCpu)
    const cpu = process.cpuUsage()
    console.log(client.torrentPort, setup, setupSeconds)
    process.stdin.resume()
    await once(process.stdin, 'end')
    console.log(cpuSeconds(cpu))
  } else {
    if (process.env.ZT_ENGINE === 'node-fragmented') torrent.on('wire', fragmentReads)
    const cpu = native ? setupCpu : process.cpuUsage()
    const start = native ? setupStart : performance.now()
    if (stream) torrent.selectStreamPieces(0, torrent.pieces.length - 1)
    if (!native && !torrent.addPeer(peer)) throw new Error('Rejected benchmark peer')
    await done
    console.log((performance.now() - start) / 1000, cpuSeconds(cpu))
    if (memory) await pipeline(torrent.files[0], createWriteStream(join(path, 'bench')))
  }
} finally {
  await promisify(client.destroy.bind(client))()
}
