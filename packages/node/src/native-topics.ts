import type { NativeSession } from './native-session.js'

type RecordData = { key: string; salt: string; value: string; seq: number; sig: string }
export type NativeItemEvent = {
  type: 'dht_item'
  subscription: number
  item: RecordData
  update: string | null
}

type Listener = (item: RecordData, hash: string | null) => void
type Watch = {
  id: number
  listeners: Set<Listener>
  latest?: NativeItemEvent
  started: Promise<NativeSession | undefined>
}

export class NativeTopics {
  readonly #watches = new Map<string, Watch>()
  #next = 0
  #closed = false

  constructor(
    private readonly open: () => Promise<NativeSession>,
    private readonly warn: (error: unknown) => void,
    readonly readOnly: boolean
  ) {}

  get active(): boolean {
    return this.#watches.size > 0
  }

  /** Follow exact bencoded BEP 44 values on a writable native DHT. */
  subscribeItem(
    key: Buffer,
    salt: Buffer,
    listener: (value: Buffer, seq: number, sig: Buffer) => void
  ): () => void {
    return this.#listen(key, salt, ({ value, seq, sig }) =>
      listener(Buffer.from(value, 'hex'), seq, Buffer.from(sig, 'hex'))
    )
  }

  /** Follow verified BEP 46 pointers only. */
  subscribeTopic(
    key: Buffer,
    salt: Buffer,
    listener: (hash: string, seq: number) => void
  ): () => void {
    return this.#listen(key, salt, ({ seq }, hash) => {
      if (hash) listener(hash, seq)
    })
  }

  #listen(publicKey: Buffer, rawSalt: Buffer, listener: Listener): () => void {
    if (this.#closed) throw new Error('client is destroyed')
    if (this.readOnly || publicKey.length !== 32 || rawSalt.length > 64)
      throw new Error('BEP 50 requires a writable DHT and valid key and salt')
    const key = publicKey.toString('hex')
    const salt = rawSalt.toString('hex')
    const target = key + salt
    let watch = this.#watches.get(target)
    if (!watch) {
      if (this.#watches.size >= 256) throw new Error('BEP 50 topic limit reached')
      const id = ++this.#next
      const started = this.open().then(async (session) => {
        if (this.#watches.get(target)?.id !== id) return
        await session.call({ op: 'dht_subscribe', subscription: id, key, salt })
        return session
      })
      watch = { id, listeners: new Set(), started }
      this.#watches.set(target, watch)
      void started.catch((error) => {
        if (this.#watches.get(target)?.id !== id) return
        this.#watches.delete(target)
        this.warn(error)
      })
    }
    const current = watch
    current.listeners.add(listener)
    const latest = current.latest
    if (latest)
      queueMicrotask(() => {
        if (current.latest === latest && current.listeners.has(listener))
          listener(latest.item, latest.update)
      })
    return () => {
      if (
        !current.listeners.delete(listener) ||
        current.listeners.size ||
        this.#watches.get(target) !== current
      )
        return
      this.#watches.delete(target)
      void current.started
        .then(async (session) => {
          if (session && !this.#closed)
            await session.call({ op: 'dht_unsubscribe', subscription: current.id })
        })
        .catch(this.warn)
    }
  }

  receive(event: NativeItemEvent): void {
    const { item, subscription, update } = event
    const watch = this.#watches.get(item.key + item.salt)
    if (
      !watch ||
      watch.id !== subscription ||
      !Number.isSafeInteger(item.seq) ||
      item.seq <= (watch.latest?.item.seq ?? -1)
    )
      return
    watch.latest = { ...event, item: { ...item } }
    for (const listener of watch.listeners) listener(item, update)
  }

  close(): void {
    this.#closed = true
    for (const watch of this.#watches.values()) watch.listeners.clear()
    this.#watches.clear()
  }
}
