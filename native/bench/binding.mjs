import { once } from 'node:events'
import { readFile } from 'node:fs/promises'
import { createInterface } from 'node:readline'

const full = ['js', 'rust-full'].includes(process.env.ZT_ENGINE)
const { createClient, NativeSession } = full
  ? await import('../../packages/node/dist/index.js')
  : await import('../../packages/node/dist/native.js')

const [, , source, root, port] = process.argv
const meta = await readFile(source)
const probe = process.env.ZT_ENGINE === 'rust-probe'
const engine = probe || process.env.ZT_ENGINE === 'rust-full' ? 'rust' : process.env.ZT_ENGINE
let waitMs
const seed = port === '0'
const address = '127.0.0.1:' + port
const input = createInterface({ input: process.stdin })[Symbol.asyncIterator]()
const native = {
  root,
  engine: 'native',
  listen: '127.0.0.1:0',
  ipv4_only: true,
  dht: false,
  trackers: false,
  ut_pex: false,
}
const raw = engine === 'addon'
const client = raw
  ? await NativeSession.open(native)
  : createClient({
      engine,
      native,
      dht: false,
      tracker: false,
      lsd: false,
      utp: false,
      natUpnp: false,
      natPmp: false,
      utPex: false,
      webSeeds: false,
      secure: false,
    })
if (!raw && !client.ready) await once(client, 'ready')

async function transfer(start) {
  const options = seed ? { overwrite: true } : { peers: [address] }
  if (raw) {
    const { id } = await client.call({ op: 'add', ...options }, meta)
    await client.call({ op: 'wait', id })
    return
  }
  const torrent = client.add(meta, { path: root, ...(engine === 'rust' && options) })
  const done = once(torrent, 'done')
  if (!seed && engine === 'js') torrent.once('ready', () => torrent.addPeer(address))
  if (probe) {
    await once(torrent, 'ready')
    await client.session.call({ op: 'wait', id: torrent.id })
    waitMs = performance.now() - start
  }
  await done
}

try {
  if (seed) {
    await transfer()
    console.log(
      raw ? (await client.call({ op: 'info' })).listen.split(':').at(-1) : client.torrentPort
    )
  } else console.log('ready')
  if ((await input.next()).done) throw new Error('Missing start signal')
  const cpu = process.cpuUsage()
  const start = performance.now()
  if (seed) {
    console.log('ok')
    await input.next()
  } else await transfer(start)
  const ms = performance.now() - start
  const { user, system } = process.cpuUsage(cpu)
  console.log(
    JSON.stringify({
      ms,
      waitMs,
      cpuMs: (user + system) / 1000,
      rssMiB: process.resourceUsage().maxRSS / 1024,
    })
  )
} finally {
  if (raw) await client.close()
  else await new Promise((resolve) => client.destroy(resolve))
}
