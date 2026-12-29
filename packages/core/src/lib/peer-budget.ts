const STEPS = [48, 64, 96, 128] as const

export class PeerBudget {
  target: number = STEPS[0]
  #probe: { previous: number; rate: number } | undefined
  #next = 2000

  sample(
    ms: number,
    rate: number,
    full: boolean,
    available: number,
    contributors: number,
    saturated: boolean
  ): void {
    const burst =
      ms < 1000 && contributors >= 40 && rate <= contributors * 375000 && available >= 96
    if ((!burst && ms < this.#next) || rate <= 0) return
    const step = STEPS.findIndex((n) => n === this.target)
    const probe = this.#probe
    this.#probe = undefined
    if (probe) {
      const growing = probe.previous < this.target
      if (!growing || rate < probe.rate * 1.08) {
        if (growing || (!saturated && rate < probe.rate * 0.95)) this.target = probe.previous
        this.#next = ms + 15000
        return
      }
      if (
        step > 1 &&
        probe.previous === STEPS[0] &&
        full &&
        !saturated &&
        available > this.target
      ) {
        this.#probe = { previous: this.target, rate }
        this.target = STEPS[step - 1]!
        this.#next = ms + 2000
        return
      }
    }
    if (saturated) {
      if (step > 0) this.target = STEPS[step - 1]!
      this.#next = ms + 3000
      return
    }
    if (!full || available <= this.target) return
    const next = burst ? (available >= 128 ? 128 : 96) : STEPS[step + 1]
    if (next) {
      this.#probe = { previous: this.target, rate }
      this.target = next
      this.#next = ms + 2000
    }
  }
}

export interface PeerDemand {
  slots(): number
  wanted: number
  playback: boolean
  review(now: number): void
  apply(grant: number): void
}

export function share(jobs: PeerDemand[], capacity: number): number[] {
  const grants = jobs.map(() => 0)
  while (capacity > 0) {
    const before = capacity
    for (const playback of [true, false, true]) {
      for (const [i, job] of jobs.entries()) {
        if (job.playback !== playback || grants[i]! >= job.wanted) continue
        grants[i] = grants[i]! + 1
        if (--capacity === 0) return grants
      }
    }
    if (before === capacity) break
  }
  return grants
}

export class PeerPool {
  #jobs = new Set<PeerDemand>()
  #timer: ReturnType<typeof setInterval> | undefined
  constructor(readonly limit: number) {
    if (!Number.isSafeInteger(limit) || limit < 1) throw new RangeError('Invalid sessionPeerLimit')
  }

  get excess(): number {
    return Math.max(0, -this.#available())
  }
  get overCapacity(): boolean {
    return this.excess > 0
  }
  get free(): number {
    return Math.max(0, this.#available())
  }
  #available(): number {
    let free = this.limit
    for (const job of this.#jobs) free -= job.slots()
    return free
  }

  add(job: PeerDemand): void {
    this.#jobs.add(job)
    if (this.#timer) return
    this.#timer = setInterval(() => {
      const jobs = [...this.#jobs]
      const now = performance.now()
      for (const item of jobs) item.review(now)
      const grants =
        jobs.reduce((n, j) => n + j.wanted, 0) > this.limit ? share(jobs, this.limit) : null
      jobs.forEach((item, i) => item.apply(grants?.[i] ?? this.limit))
    }, 500)
    this.#timer.unref?.()
  }

  remove(job: PeerDemand): void {
    this.#jobs.delete(job)
    if (!this.#jobs.size) {
      clearInterval(this.#timer)
      this.#timer = undefined
    }
  }
}
