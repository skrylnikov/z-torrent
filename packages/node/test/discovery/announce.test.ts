import { DHT } from '@z-torrent/node/dht'
import { expect, test } from 'vitest'
import { randomBytes } from 'uint8-util'

import { Discovery } from '../../src/discovery/index.js'

test('periodic dht announce emits dhtAnnounce', () => {
  return new Promise<void>((resolve, reject) => {
    const dht = new DHT({ bootstrap: false })
    const discovery = new Discovery({
      infoHash: randomBytes(20),
      peerId: randomBytes(20),
      port: 6000,
      dht,
      intervalMs: 80,
    })

    let count = 0
    const failTimer = setTimeout(() => {
      discovery.destroy(() => {
        dht.destroy(() => reject(new Error(`expected at least 4 dhtAnnounce events, got ${count}`)))
      })
    }, 12_000)

    discovery.on('dhtAnnounce', () => {
      count += 1
      if (count >= 4) {
        clearTimeout(failTimer)
        discovery.destroy(() => {
          dht.destroy(() => resolve())
        })
      }
    })
  })
})

test('BEP 33 updates both hybrid swarms when verification completes during announce', async () => {
  const dht = new DHT({ bootstrap: false })
  const v1 = randomBytes(20)
  const v2 = randomBytes(20)
  let seed = false
  const calls: [string, boolean][] = []
  const pending: (() => void)[] = []
  dht.announce = (hash, _port, cb, opts): void => {
    calls.push([String(hash), !!opts?.seed])
    pending.push(() => cb?.(null))
  }
  const discovery = new Discovery({
    infoHash: v1,
    infoHashV2Truncated: v2,
    peerId: randomBytes(20),
    port: 6881,
    dht,
    lsd: false,
    tracker: false,
    isSeed: () => seed,
  })
  try {
    seed = true
    discovery.complete()
    for (let i = 0; i < 4; i++) pending.shift()!()
    discovery.complete()
    const first = Buffer.from(v1).toString('hex')
    const second = Buffer.from(v2).toString('hex')
    expect(calls).toEqual([
      [first, false],
      [second, false],
      [first, true],
      [second, true],
    ])
  } finally {
    discovery.destroy()
    dht.destroy()
  }
})
