import { createHash } from 'node:crypto'

import { decodeValue } from './codec.js'
import { signItem, type DhtPublication } from './publication.js'

type RecordData = {
  bytes: Buffer
  topic: boolean
  hash: string
  signed?: { key: string; salt: string; seq: number; sig: string }
}

type Write = (item: RecordData, cas?: number) => Promise<number>
type Lookup = (hash: string, salt: string) => Promise<{ seq?: number; sig?: string } | null>

export class DhtPublisher {
  readonly #jobs = new Map<string, { item: RecordData; timer?: NodeJS.Timeout }>()
  #closed = false
  readonly #pending = new Set<string>()

  constructor(
    private readonly write: Write,
    private readonly lookup: Lookup,
    private readonly warn: (error: Error) => void
  ) {}

  readonly put = async (
    value: Uint8Array,
    options?: DhtPublication | { republish: boolean }
  ): Promise<{ hash: string; stored: number }> => {
    if (this.#closed) throw new Error('client is destroyed')
    if (value.length > 1000) throw new Error('Value too large')
    const bytes = Buffer.from(value)
    const publication = options && 'key' in options ? options : undefined
    if (options && !publication && Object.keys(options).some((key) => key !== 'republish'))
      throw new Error('Missing publication key')
    const republish = options?.republish === true
    const cas = publication?.cas
    const digest = createHash('sha1')
    if (publication) digest.update(publication.key, 'hex').update(publication.salt ?? '', 'hex')
    else digest.update(bytes)
    const hash = digest.digest('hex')
    const item: RecordData = { bytes, hash, topic: publication?.topic === true }
    if (item.topic) decodeValue(bytes)
    if (publication) {
      const { key, salt = '', seq } = publication
      const sig = (await signItem(bytes, publication)).toString('hex')
      item.signed = { key, salt, seq, sig }
    }
    if (this.#closed) throw new Error('client is destroyed')
    if (this.#pending.has(hash)) throw new Error('DHT publication already in progress')
    if (republish && !this.#jobs.has(hash) && this.#jobs.size + this.#pending.size >= 128)
      throw new Error('DHT republication limit reached')
    if (republish) this.#pending.add(hash)
    let stored: number
    try {
      stored = await this.write(item, cas)
    } finally {
      if (republish) this.#pending.delete(hash)
    }
    const previous = this.#jobs.get(hash)?.item.signed
    if (!this.#closed && (!previous || (item.signed && item.signed.seq >= previous.seq))) {
      this.stop(hash)
      if (republish) {
        this.#jobs.set(hash, { item })
        this.#schedule(item)
      }
    }
    return { hash, stored }
  }

  #schedule(item: RecordData): void {
    const job = this.#jobs.get(item.hash)
    if (job?.item !== item) return
    job.timer = setTimeout(() => void this.#refresh(item), 3_600_000).unref()
  }

  async #refresh(item: RecordData): Promise<void> {
    const { hash, signed } = item
    try {
      const current = signed && (await this.lookup(hash, signed.salt))
      if (this.#jobs.get(hash)?.item !== item) return
      if (
        signed &&
        current?.seq !== undefined &&
        current.seq >= signed.seq &&
        (current.seq !== signed.seq || current.sig !== signed.sig)
      ) {
        this.stop(hash)
        this.warn(new Error('Stopped republication of stale or conflicting DHT record ' + hash))
        return
      }
      try {
        await this.write(item)
      } catch (error) {
        // Some holders refresh identical signed items but still return BEP 44 error 302.
        if (
          !signed ||
          current?.sig !== signed.sig ||
          !(error instanceof Error) ||
          !/\b302\b/.test(error.message)
        )
          throw error
      }
    } catch (error) {
      if (this.#jobs.get(hash)?.item === item)
        this.warn(error instanceof Error ? error : new Error(String(error)))
    } finally {
      this.#schedule(item)
    }
  }

  readonly stop = (hash: string): void => {
    const target = hash.toLowerCase()
    clearTimeout(this.#jobs.get(target)?.timer)
    this.#jobs.delete(target)
  }

  close(): void {
    this.#closed = true
    for (const hash of this.#jobs.keys()) this.stop(hash)
  }
}
