import { createHash } from 'node:crypto'
import { once } from 'node:events'
import { open, readFile, writeFile } from 'node:fs/promises'
import { connect, createServer } from 'node:net'
import { join } from 'node:path'

import { parseTorrentSync } from '../../packages/parse/dist/index.js'

const [, , source, path, port] = process.argv
const mode = process.env.ZT_ENGINE
const { length, pieceLength, pieces } = parseTorrentSync(await readFile(source))
const file = join(path, 'bench')
const host = '127.0.0.1'

async function loadSeed() {
  const data = Buffer.allocUnsafe(length)
  const handle = await open(file)
  try {
    let offset = 0
    while (offset < length) {
      const { bytesRead } = await handle.read(data, offset, Math.min(8 * 2 ** 20, length - offset))
      if (!bytesRead) throw new Error('Truncated seed')
      offset += bytesRead
    }
    return data
  } finally {
    await handle.close()
  }
}

function cpuSeconds(start) {
  const { user, system } = process.cpuUsage(start)
  return (user + system) / 1e6
}

function verify(data, index) {
  const start = index * pieceLength
  const piece = data.subarray(start, start + pieceLength)
  if (createHash('sha1').update(piece).digest('hex') !== pieces[index]) {
    throw new Error(`Invalid piece ${index}`)
  }
}

if (mode === 'copy' || mode === 'sha1') {
  const data = await loadSeed()
  const target = mode === 'copy' ? Buffer.allocUnsafe(length).fill(0) : null
  const cpu = process.cpuUsage()
  const start = performance.now()
  if (target) {
    data.copy(target)
  } else {
    for (let index = 0; index < pieces.length; index++) verify(data, index)
  }
  const elapsed = (performance.now() - start) / 1000
  const used = cpuSeconds(cpu)
  if (target && !target.equals(data)) throw new Error('Memory copy differs')
  console.log(elapsed, used)
} else if (Number(port) === 0) {
  const data = await loadSeed()
  const server = createServer(async (socket) => {
    server.close()
    for (let start = 0; start < length; start += pieceLength) {
      if (!socket.write(data.subarray(start, start + pieceLength))) await once(socket, 'drain')
    }
    socket.end()
  })
  server.listen(0, host)
  await once(server, 'listening')
  const cpu = process.cpuUsage()
  console.log(server.address().port)
  process.stdin.resume()
  await once(process.stdin, 'end')
  console.log(cpuSeconds(cpu))
} else {
  const data = Buffer.allocUnsafe(length).fill(0)
  let received = 0
  let verified = 0
  const cpu = process.cpuUsage()
  const start = performance.now()
  const socket = connect(Number(port), host)
  socket.on('data', (chunk) => {
    if (received + chunk.length > length) throw new Error('Unexpected extra bytes')
    chunk.copy(data, received)
    received += chunk.length
    if (mode === 'tcp-sha1') {
      while (
        verified < pieces.length &&
        received >= Math.min((verified + 1) * pieceLength, length)
      ) {
        verify(data, verified++)
      }
    }
  })
  await once(socket, 'end')
  if (received !== length) throw new Error('Truncated TCP transfer')
  console.log((performance.now() - start) / 1000, cpuSeconds(cpu))
  await writeFile(file, data)
}
