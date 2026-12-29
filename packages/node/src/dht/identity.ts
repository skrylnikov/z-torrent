import { crc32c, publicAddress } from '@z-torrent/core/utils'

const MASK4 = [3, 15, 63, 255]
const MASK6 = [1, 3, 7, 15, 31, 63, 127, 255]

function prefix(id: Buffer, ip: number[]): number {
  const mask = ip.length === 4 ? MASK4 : MASK6
  const bytes = mask.map((m, i) => ip[i]! & m)
  bytes[0] = bytes[0]! | ((id[19]! & 7) << 5)
  return crc32c(bytes) >>> 11
}

/** Bind the top 21 bits without changing the configured base ID. */
export function bindId(id: Buffer, host: string): Buffer {
  const ip = publicAddress(host)
  if (!ip || id.length !== 20) return id
  const bound = Buffer.from(id)
  bound.writeUIntBE((prefix(id, ip) << 3) | (id[2]! & 7), 0, 3)
  return bound
}

export function validId(id: Buffer, host: string): boolean {
  const ip = publicAddress(host)
  return !ip || id.length !== 20 || id.readUIntBE(0, 3) >>> 3 === prefix(id, ip)
}

/** One vote per /24 or /48, from matched KRPC replies only. */
export class AddressVotes {
  #votes = new Map<string, { host: string; time: number }>()

  record(source: string, host: string): boolean {
    const from = publicAddress(source)
    if (!from || publicAddress(host)?.length !== from.length) return false
    const network = from.slice(0, from.length === 4 ? 3 : 6).join('.')
    const now = Date.now()
    this.#votes.delete(network)
    for (const [key, vote] of this.#votes) {
      if (now - vote.time < 600_000 && this.#votes.size < 32) break
      this.#votes.delete(key)
    }
    this.#votes.set(network, { host, time: now })
    let count = 0
    for (const vote of this.#votes.values()) if (vote.host === host) count++
    return count >= 3 && count * 2 > this.#votes.size
  }
}
