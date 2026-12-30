import { parseUpdateSource } from '@z-torrent/core/parse'

type Revision = { hash: string; seq: number; magnet: string }

export function pinnedRevision(magnet: string, hash: string, seq: number): Revision {
  const extras = new URLSearchParams()
  for (const [name, value] of new URL(magnet).searchParams)
    if (['dn', 'tr', 'so', 'ws', 'x.pe'].includes(name)) extras.append(name, value)
  const topic = hash.length === 64 ? 'btmh:1220' : 'btih:'
  return {
    hash,
    seq,
    magnet: `magnet:?xt=urn:${topic}${hash}` + (extras.size ? '&' + extras.toString() : ''),
  }
}

interface UpdateClient {
  destroyed: boolean
  resolveUpdate(magnet: string): Promise<Revision>
  emit(event: 'warning', error: Error): boolean
}

export class UpdateSubscriptions {
  readonly #active = new Set<() => void>()

  constructor(
    private readonly client: UpdateClient,
    private readonly watch?: (
      magnet: string,
      source: { key: string; salt: string },
      push: (revision: Revision) => void
    ) => (() => void) | undefined
  ) {}

  readonly subscribe = (
    magnet: string,
    notify: (revision: Revision) => void | Promise<void>,
    intervalMs = 900_000
  ): (() => void) => {
    if (this.client.destroyed) throw new Error('client is destroyed')
    const source = parseUpdateSource(magnet)
    if (!source) throw new Error('Missing BEP 46 source')
    if (!Number.isInteger(intervalMs) || intervalMs < 60_000 || intervalMs > 2_147_483_647)
      throw new RangeError('Update interval must be 60000 to 2147483647 ms')
    if (this.#active.size >= 1024) throw new Error('Update subscription limit reached')

    let timer: NodeJS.Timeout | undefined
    let lastSeq = -1
    let leave: (() => void) | undefined
    let busy = false
    let pending: Revision | undefined
    const stop = (): void => {
      leave?.()
      clearTimeout(timer)
      this.#active.delete(stop)
    }
    const warn = (error: unknown): void => {
      if (this.#active.has(stop))
        this.client.emit('warning', error instanceof Error ? error : new Error(String(error)))
    }
    const deliver = async (revision: Revision): Promise<void> => {
      if (!this.#active.has(stop) || revision.seq <= lastSeq) return
      lastSeq = revision.seq
      if (busy) {
        pending = revision
        return
      }
      busy = true
      while (this.#active.has(stop)) {
        try {
          await notify(revision)
        } catch (error) {
          warn(error)
        }
        if (!pending) break
        revision = pending
        pending = undefined
      }
      busy = false
    }
    const poll = async (): Promise<void> => {
      try {
        await deliver(await this.client.resolveUpdate(magnet))
      } catch (error) {
        warn(error)
      } finally {
        if (this.#active.has(stop)) timer = setTimeout(poll, intervalMs).unref()
      }
    }
    this.#active.add(stop)
    try {
      leave = this.watch?.(magnet, source, (revision) => void deliver(revision))
    } catch (error) {
      warn(error)
    }
    void poll()
    return stop
  }

  close(): void {
    for (const stop of this.#active) stop()
  }
}
