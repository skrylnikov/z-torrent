/** Remove an item in constant time by moving the last item into its slot. */
export function arrayRemove<T>(items: T[], index: number): void {
  if (index < 0 || index >= items.length) return
  const last = items.pop()!
  if (index < items.length) items[index] = last
}

/** Shuffle in place, selecting only as many items as the caller consumes. */
export function* randomOrder<T>(items: T[]): Generator<T> {
  for (let i = 0; i < items.length; i++) {
    const j = i + Math.floor(Math.random() * (items.length - i))
    const item = items[j]!
    items[j] = items[i]!
    items[i] = item
    yield item
  }
}
