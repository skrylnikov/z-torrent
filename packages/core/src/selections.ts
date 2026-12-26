/**
 * Piece selection logic — platform-agnostic.
 * Manages which pieces to download and their priority.
 */

export interface MinimalSelectionItem {
  from: number
  to: number
}

export interface SelectionItem extends MinimalSelectionItem {
  offset: number
  priority?: number
  notify?: () => void
  remove?: () => void
  isStreamSelection?: boolean
}

export interface NotificationItem extends MinimalSelectionItem {
  notify: () => void
}

export function isLowerIntersecting(
  newItem: MinimalSelectionItem,
  existing: MinimalSelectionItem
): boolean {
  return newItem.from <= existing.to + 1 && newItem.from > existing.from && newItem.to > existing.to
}

export function isUpperIntersecting(
  newItem: MinimalSelectionItem,
  existing: MinimalSelectionItem
): boolean {
  return newItem.to >= existing.from - 1 && newItem.to < existing.to && newItem.from < existing.from
}

export function isInsideExisting(
  newItem: MinimalSelectionItem,
  existing: MinimalSelectionItem
): boolean {
  const existingIntervalSize = existing.to - existing.from
  const newItemIntervalSize = newItem.to - newItem.from
  return (
    newItem.from >= existing.from &&
    newItem.to <= existing.to &&
    newItemIntervalSize < existingIntervalSize
  )
}

export function isCoveringExisting(
  newItem: MinimalSelectionItem,
  existing: MinimalSelectionItem
): boolean {
  return newItem.from <= existing.from && newItem.to >= existing.to
}

export const isIntersecting =
  (newItem: MinimalSelectionItem, existing: MinimalSelectionItem) => (): boolean =>
    isLowerIntersecting(newItem, existing) ||
    isUpperIntersecting(newItem, existing) ||
    isInsideExisting(newItem, existing) ||
    isCoveringExisting(newItem, existing)

export class Selections {
  private _items: SelectionItem[] = []

  remove(item: MinimalSelectionItem & { isStreamSelection?: boolean }): void {
    for (let i = 0; i < this._items.length; i++) {
      const existing = this._items[i]!
      if (!existing.isStreamSelection !== !item.isStreamSelection) continue

      if (existing.isStreamSelection) {
        if (existing.from === item.from && existing.to === item.to) {
          this._items.splice(i, 1)
          break
        }
        continue
      }

      if (item.to < existing.from || item.from > existing.to) continue

      const remaining: SelectionItem[] = []
      if (existing.from < item.from) remaining.push({ ...existing, to: item.from - 1 })
      if (existing.to > item.to) remaining.push({ ...existing, from: item.to + 1 })
      this._items.splice(i, 1, ...remaining)
      i += remaining.length - 1
    }
  }

  private _mergePriorityAndNotify(newItem: SelectionItem, existing: SelectionItem): void {
    if ((existing.priority ?? 0) > (newItem.priority ?? 0)) {
      if (existing.priority === undefined) delete newItem.priority
      else newItem.priority = existing.priority
    }

    if (newItem.notify && existing.notify) {
      const oldNotify = newItem.notify
      newItem.notify = () => {
        oldNotify()
        existing.notify?.()
      }
    } else {
      if (existing.notify) newItem.notify = existing.notify
    }
  }

  concatenate(newItem: SelectionItem): void {
    for (let i = 0; i < this._items.length; i++) {
      const existing = this._items[i]!

      if (!existing.isStreamSelection) {
        if (isLowerIntersecting(newItem, existing)) {
          newItem.from = existing.from
        } else if (isUpperIntersecting(newItem, existing)) {
          newItem.to = existing.to
        } else if (isInsideExisting(newItem, existing)) {
          newItem.from = existing.from
          newItem.to = existing.to
        } else if (isCoveringExisting(newItem, existing)) {
          continue
        } else {
          continue
        }
        this._mergePriorityAndNotify(newItem, existing)
      }
    }

    this.remove(newItem)
  }

  insert(newItem: SelectionItem): void {
    if (newItem.from > newItem.to) {
      throw new Error('Invalid interval')
    }
    if (!newItem.isStreamSelection) this.concatenate(newItem)
    this._items.push(newItem)
  }

  sort(sortFn: (a: SelectionItem, b: SelectionItem) => number = (a, b) => a.from - b.from): void {
    this._items.sort(sortFn)
  }

  get length(): number {
    return this._items.length
  }

  get(index: number): SelectionItem | undefined {
    return this._items[index]
  }

  /** For testing: returns items as {from, to}[] */
  toArray(): Array<{ from: number; to: number }> {
    return this._items.map(({ from, to }) => ({ from, to }))
  }

  swap(i: number, j: number): void {
    const temp = this._items[i]
    const other = this._items[j]
    if (!temp || !other) throw new RangeError('Selection index out of bounds')
    this._items[i] = other
    this._items[j] = temp
  }

  clear(): void {
    this._items.length = 0
  }

  *[Symbol.iterator](): Generator<SelectionItem & { remove: () => void }> {
    for (let i = 0; i < this._items.length; i++) {
      const item = this._items[i]
      const removeFn = () => {
        this._items.splice(i, 1)
        i--
      }
      const result = Object.assign({}, item, { remove: removeFn })
      yield result
    }
  }
}
