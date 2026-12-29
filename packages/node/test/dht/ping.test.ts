import { expect, test, vi } from 'vitest'

import type { KRpcNode } from '../../src/dht/codec.js'
import { Rpc } from '../../src/dht/rpc.js'
import { DHT } from '../../src/dht/index.js'

test('bucket pings check one candidate at a time and retain only the latest pending check', () => {
  const rpc = new Rpc({ bootstrap: false })
  const query = vi.spyOn(rpc, 'query').mockImplementation(() => {})
  const dht = new DHT({ krpc: rpc, bootstrap: false })
  const swaps: number[] = []
  const ping = (port: number): void => {
    const node: KRpcNode = { host: '127.0.0.1', port }
    rpc.emit('ping', [node], (dead) => swaps.push(dead.port))
  }
  try {
    ping(1)
    ping(2)
    ping(3)
    expect(query).toHaveBeenCalledOnce()
    query.mock.calls[0]![2](new Error('timeout'))
    expect(query).toHaveBeenCalledTimes(2)
    expect(query.mock.calls[1]![0].port).toBe(3)
    query.mock.calls[1]![2](new Error('timeout'))
    expect(swaps).toEqual([1, 3])
    ping(4)
    ping(5)
  } finally {
    dht.destroy()
  }
  query.mock.calls[2]![2](new Error('closed'))
  expect(query).toHaveBeenCalledTimes(3)
  expect(swaps).toEqual([1, 3])
})
