import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'

const requireNode = createRequire(new URL('../../packages/node/package.json', import.meta.url))

export async function createClient(engine) {
  const webtorrent = engine === 'webtorrent'
  const Client = webtorrent
    ? (await import(pathToFileURL(requireNode.resolve('webtorrent')))).default
    : (await import('../../packages/node/dist/index.js')).ZTorrent
  return new Client({
    dht: false,
    lsd: false,
    tracker: false,
    natUpnp: false,
    natPmp: false,
    utp: false,
    utPex: false,
    webSeeds: false,
    secure: webtorrent ? 0 : false,
  })
}
