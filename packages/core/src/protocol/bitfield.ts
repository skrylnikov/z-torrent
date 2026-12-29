/** BitTorrent numbers bits from the most significant bit of each byte. */
export class BitField {
  buffer: Uint8Array
  readonly #maxBytes: number

  constructor(data: number | Uint8Array = 0, options?: { grow?: number }) {
    this.buffer = typeof data === 'number' ? new Uint8Array(Math.ceil(data / 8)) : data
    this.#maxBytes = Math.ceil((options?.grow ?? 0) / 8)
  }

  get length(): number {
    return this.buffer.length * 8
  }

  get(index: number): boolean {
    return index >= 0 && index < this.length && !!(this.buffer[index >>> 3]! & (128 >> (index & 7)))
  }

  #resize(bytes: number): void {
    if (bytes <= this.buffer.length || bytes > this.#maxBytes) return
    const next = new Uint8Array(bytes)
    next.set(this.buffer)
    this.buffer = next
  }

  set(index: number, value = true): void {
    if (!Number.isInteger(index) || index < 0 || index > 0xffffffff) return
    const byte = index >>> 3
    if (byte >= this.buffer.length) {
      if (!value || byte >= this.#maxBytes) return
      this.#resize(Math.min(this.#maxBytes, Math.max(byte + 1, this.buffer.length * 2)))
    }
    const mask = 128 >> (index & 7)
    const current = this.buffer[byte]!
    this.buffer[byte] = value ? current | mask : current & ~mask
  }

  setAll(bits: ArrayLike<boolean>, offset = 0): void {
    this.#resize(Math.min(this.#maxBytes, Math.ceil((offset + bits.length) / 8)))
    for (let i = 0; i < bits.length && offset + i < this.length; i++) {
      this.set(offset + i, !!bits[i])
    }
  }

  forEach(fn: (bit: boolean, index: number) => void, start = 0, end = this.length): void {
    for (let i = start; i < end; i++) fn(this.get(i), i)
  }

  isEmpty(): boolean {
    return !this.buffer.some(Boolean)
  }
}
