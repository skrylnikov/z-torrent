export type Row = {
  id: string
  name: string
  size: number
  done: number
  down: number
  up: number
  peers: number
  seeds: number
  lifetime: [number, number]
  uploaded: number
  queued: boolean
  paused: boolean
  finished: boolean
  error: string | null
  known: number
}
export type Info = {
  reused_bytes: number
  signatures?: string[] | null
  update_host?: string | null
  feed_items?: number[] | null
  files: [string, number, number][]
  trackers: [string, string][]
  connections: [string, boolean, string, number, number, number, boolean][]
  facts: [string, string | number][]
  folder: string
  piece: number
  pieces: number
  private: boolean
  version: string
}
