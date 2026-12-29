import { randomBytes } from 'node:crypto'
import { SocketAddress } from 'node:net'

import { publicAddress } from '@z-torrent/core/utils'

import { decodeNodes, type KRpcMessage } from './codec.js'
import type { KRpc } from './rpc.js'

/** One BEP 51 response. IDs and info hashes are hexadecimal, interval is in seconds. */
export interface DhtSample {
  id: string
  interval: number
  num: number
  samples: string[]
  nodes: { id: string; addr: string }[]
}

export function loopback(host: string): boolean {
  return host === '::1' || host.startsWith('127.')
}

export function parseSample(r: NonNullable<KRpcMessage['r']>, local: boolean): DhtSample | null {
  const { id, interval, num, samples } = r
  if (samples === undefined) return null
  if (
    interval === undefined ||
    interval < 0 ||
    interval > 21600 ||
    num === undefined ||
    samples.length % 20 ||
    samples.length / 20 > num
  )
    throw new Error('Invalid DHT sample')
  const nodes: DhtSample['nodes'] = []
  for (const family of [4, 6] as const) {
    const data = family === 4 ? r.nodes : r.nodes6
    if (!data) continue
    if (data.length % (family === 4 ? 26 : 38)) throw new Error('Invalid compact node length')
    for (const node of decodeNodes(data, 20, family)) {
      if (!publicAddress(node.host) && !(local && loopback(node.host))) continue
      const host = family === 4 ? node.host : '[' + node.host + ']'
      nodes.push({ id: node.id.toString('hex'), addr: host + ':' + node.port })
    }
  }
  const hashes: string[] = []
  for (let i = 0; i < samples.length; i += 20) hashes.push(samples.toString('hex', i, i + 20))
  return { id: id.toString('hex'), interval, num, samples: hashes, nodes }
}

export class SampleRequests {
  readonly #until = new Map<string, number>()

  clear(): void {
    this.#until.clear()
  }

  async query(rpc: KRpc, addr: string, target?: string): Promise<DhtSample | null> {
    const endpoint = SocketAddress.parse(addr)
    if (
      !endpoint?.port ||
      endpoint.address.startsWith('::ffff:') ||
      (!publicAddress(endpoint.address) && !loopback(endpoint.address)) ||
      rpc.supports?.(endpoint.address) === false
    )
      throw new Error('Invalid DHT sample endpoint')
    if (rpc.id.length !== 20 || (target !== undefined && !/^[a-f0-9]{40}$/i.test(target)))
      throw new Error('Invalid DHT sample target')
    const { address: host, port } = endpoint
    const key = host + ':' + port
    const now = Date.now()
    for (const [address, until] of this.#until) if (until <= now) this.#until.delete(address)
    if (this.#until.has(key)) throw new Error('DHT sample pending or within refresh interval')
    if (this.#until.size >= 4096) throw new Error('DHT sample request limit reached')
    this.#until.set(key, Infinity)
    try {
      const a = {
        id: rpc.id,
        target: target ? Buffer.from(target, 'hex') : randomBytes(20),
        want: ['n4', 'n6'],
      }
      const reply = await new Promise<KRpcMessage | undefined>((resolve, reject) => {
        rpc.query({ host, port }, { q: 'sample_infohashes', a }, (err, message) => {
          if (err && message?.y !== 'e' && (err as NodeJS.ErrnoException).code !== 'ETIMEDOUT')
            return reject(err)
          resolve(message)
        })
      })
      const sample = reply?.r ? parseSample(reply.r, loopback(host)) : null
      if (sample?.interval && this.#until.has(key))
        this.#until.set(key, Date.now() + sample.interval * 1000)
      return sample
    } finally {
      if (this.#until.get(key) === Infinity) this.#until.delete(key)
    }
  }
}
