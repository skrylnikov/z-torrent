import { Transform } from 'streamx'

const TICK_MS = 100
const WINDOW = 50

/** Rolling bytes per second over five seconds, with a one-second minimum sample. */
export function throughput(): (bytes?: number) => number {
  const bins = new Float64Array(WINDOW)
  const start = performance.now()
  let last = 0
  let total = 0
  return (bytes = 0): number => {
    const tick = Math.floor((performance.now() - start) / TICK_MS)
    if (tick - last >= WINDOW) {
      bins.fill(0)
      total = 0
      last = tick
    }
    while (last < tick) {
      const index = ++last % WINDOW
      total -= bins[index]!
      bins[index] = 0
    }
    const index = tick % WINDOW
    bins[index] = bins[index]! + bytes
    total += bytes
    return (total * 10) / Math.max(10, Math.min(WINDOW, tick + 1))
  }
}

type Pending = { data: Uint8Array; done: (err: Error | null, data: unknown) => void }

/** One shared byte budget and wakeup timer per direction, across all peers. */
export class ThrottleGroup {
  readonly #streams = new Set<Transform>()
  readonly #pending = new Map<Transform, Pending>()
  #timer: ReturnType<typeof setTimeout> | undefined
  #rate = -1
  #credit = 0
  #last: number | undefined
  #running = false

  constructor(rate: number) {
    if (!this.setLimit(rate)) throw new RangeError('Invalid bandwidth limit')
  }

  get rate(): number {
    return this.#rate
  }

  setLimit(rate: number): boolean {
    if (!Number.isFinite(rate) || (rate < 0 && rate !== -1)) return false
    const next = Math.round(rate)
    if (next === this.#rate) return true
    this.#rate = next
    this.#last = undefined
    this.#credit = 0
    clearTimeout(this.#timer)
    this.#timer = undefined
    this.#drain()
    return true
  }

  throttle(): Transform {
    const stream = new Transform({
      transform: (data: Uint8Array, done): void => {
        if (this.#rate < 0 || !data.length) return done(null, data)
        this.#pending.set(stream, { data, done })
        this.#drain()
      },
      predestroy: (): void => {
        this.#streams.delete(stream)
        const pending = this.#pending.get(stream)
        this.#pending.delete(stream)
        pending?.done(null, null)
        if (!this.#pending.size) {
          clearTimeout(this.#timer)
          this.#timer = undefined
        }
      },
    })
    if (!this.#streams.size) {
      this.#last = undefined
      this.#credit = 0
    }
    this.#streams.add(stream)
    stream.once('close', () => this.#streams.delete(stream))
    return stream
  }

  #drain(): void {
    if (this.#running || this.#timer !== undefined || !this.#pending.size) return
    this.#running = true
    try {
      const now = performance.now()
      const elapsed = now - (this.#last ?? now)
      this.#credit = Math.min(this.#rate, this.#credit + (elapsed * this.#rate) / 1000)
      this.#last = now
      const quota = Math.max(1, Math.floor(this.#credit / this.#pending.size))
      while (this.#pending.size && this.#rate !== 0) {
        const [stream, task] = this.#pending.entries().next().value!
        const { data, done } = task
        if (this.#rate > 0 && this.#credit < 1) {
          const target = Math.min(data.length, Math.max(1, this.#rate / 20))
          const delay = Math.ceil(((target - this.#credit) * 1000) / this.#rate)
          this.#timer = setTimeout(() => {
            this.#timer = undefined
            this.#drain()
          }, delay)
          return
        }
        const share = this.#rate < 0 ? data.length : Math.min(quota, Math.floor(this.#credit))
        this.#pending.delete(stream)
        this.#credit -= Math.min(share, data.length)
        if (share >= data.length) {
          done(null, data)
        } else {
          // Move unfinished writes behind other peers before delivering the slice.
          task.data = data.subarray(share)
          this.#pending.set(stream, task)
          stream.push(data.subarray(0, share))
        }
      }
    } finally {
      this.#running = false
    }
  }

  destroy(): void {
    for (const stream of this.#streams) stream.destroy()
    this.#streams.clear()
  }
}
