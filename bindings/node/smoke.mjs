import assert from 'node:assert/strict'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname } from 'node:path'

import { createClient, NativeSession } from '@z-torrent/node/native'

const target = process.argv[2]
if (target === 'missing') {
  await assert.rejects(NativeSession.open({}), /optional dependencies enabled/)
  console.log('Missing optional package reported correctly')
} else {
  const { addonPath } = await import('@z-torrent/native')
  assert.ok(addonPath.includes('/node_modules/' + target + '/'))
  assert.equal(createRequire(import.meta.url)(addonPath).abiVersion, 1)
  const options = {
    native: { listen: '127.0.0.1:0' },
    dht: false,
    tracker: false,
    lsd: false,
    natUpnp: false,
    natPmp: false,
    utp: false,
  }
  const source = createClient(options)
  const targetClient = createClient(options)
  try {
    await Promise.all([once(source, 'ready'), once(targetClient, 'ready')])
    const data = Buffer.alloc(65553, 42)
    const seed = source.seed(data, { name: 'test.bin', announce: [] })
    await once(seed, 'seed')
    const copy = targetClient.add(seed.torrentFile, { peers: ['127.0.0.1:' + source.torrentPort] })
    await once(copy, 'done')
    assert.deepEqual(Buffer.from(await copy.files[0].arrayBuffer()), data)
    const libs =
      process.platform === 'linux'
        ? readFileSync('/proc/self/maps', 'utf8')
            .split('\n')
            .map((line) => line.split(/\s+/).at(-1))
        : process.report.getReport().sharedObjects
    const names =
      process.platform === 'darwin'
        ? [
            'libssl.3.dylib',
            'libcrypto.3.dylib',
            'libdatachannel.0.dylib',
            'libztorrent_rust_native.dylib',
          ]
        : ['libdatachannel.so.0.24', 'libztorrent_rust_native.so']
    for (const lib of [...names, 'ztorrent.node'])
      assert.ok(libs.includes(dirname(addonPath) + '/' + lib), 'missing local ' + lib)
    console.log(target, process.version, 'automatic resolution and transfer passed')
  } finally {
    await Promise.all(
      [source, targetClient].map((client) => new Promise((resolve) => client.destroy(resolve)))
    )
  }
}
