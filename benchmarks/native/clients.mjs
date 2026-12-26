import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'

const requireNode = createRequire(new URL('../../packages/node/package.json', import.meta.url))

export async function createClient(engine, root) {
  const options = {
    dht: false,
    lsd: false,
    tracker: false,
    natUpnp: false,
    natPmp: false,
    utp: false,
    utPex: false,
    webSeeds: false,
  }
  if (engine === 'node-rust') {
    const { createClient } = await import('../../packages/node/dist/native.js')
    return createClient({
      ...options,
      native: { root, listen: '127.0.0.1:0', ipv4_only: true },
    })
  }
  const webtorrent = engine === 'webtorrent'
  const Client = webtorrent
    ? (await import(pathToFileURL(requireNode.resolve('webtorrent')))).default
    : (await import('../../packages/node/dist/index.js')).ZTorrent
  return new Client({ ...options, secure: webtorrent ? 0 : false })
}
