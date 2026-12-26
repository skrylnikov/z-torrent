export type Traffic = [number, number]

export function ratio([down, up]: Traffic): string {
  return down ? (up / down).toFixed(2) : up ? '∞' : '—'
}
