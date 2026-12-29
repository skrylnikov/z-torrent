import { crc32c, publicAddress } from '../utils/peer-address.js'

export const NEUTRAL_PRIORITY = 0x7fffffff

/** BEP 40 uses one independent public address per family and torrent. */
export class PeerPriority {
  #local = new Map<number, number[]>()
  #bound = 0
  #port = 0

  bind(host: string | undefined, port: number): void {
    this.#port = port
    const bytes = publicAddress(host)
    if (bytes) {
      this.#bound = bytes.length
      this.#local.set(bytes.length, bytes)
    }
  }

  observe(host: unknown): void {
    const bytes = publicAddress(host)
    if (bytes && bytes.length !== this.#bound) this.#local.set(bytes.length, bytes)
  }

  rank(host: string | undefined, port: number | undefined): number | undefined {
    if (!this.#local.size) return undefined
    const remote = publicAddress(host)
    if (!remote) return undefined
    const local = this.#local.get(remote.length)?.slice()
    if (!local) return undefined

    const diff = local.findIndex((byte, i) => byte !== remote[i])
    if (diff === -1) {
      if (!this.#port || !port || port > 65535) return undefined
      const low = Math.min(this.#port, port)
      const high = Math.max(this.#port, port)
      return crc32c([low >>> 8, low & 255], [high >>> 8, high & 255])
    }
    const prefix = local.length === 4 ? 2 : 6
    for (let i = Math.max(prefix, diff + 1); i < local.length; i++) {
      local[i] = local[i]! & 0x55
      remote[i] = remote[i]! & 0x55
    }
    return local[diff]! < remote[diff]! ? crc32c(local, remote) : crc32c(remote, local)
  }
}
