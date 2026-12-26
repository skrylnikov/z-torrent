import type { Slot } from './sidebar.js'

export type Track = { has_cover: boolean; row: number; url: string; mime: string }

export type PanelView = {
  title: string
  rows: { label: string; value: string; progress: number | null; media?: number }[]
}

export type Package = {
  automation?: 'watch' | 'cleaner'
  options: {
    automatic: boolean
    folder: string | null
    rule: {
      ratio: number
      hours: number
      ratio_enabled: boolean
      hours_enabled: boolean
      any: boolean
      files: boolean
    }
  }
  panel: boolean
  id: string
  route: string
  port: number
  enabled: boolean
  running: boolean
  writable: boolean
  delete: boolean
  can_write: boolean
  can_delete: boolean
  error?: string
}

export type State = {
  catalog: { id: string; title: string; ru: string; en: string }[]
  sidebar: Slot[]
  external: boolean
  runtime: boolean
  packages: Package[]
  error?: string
}
export type Playback = { id: string; tracks: Track[]; view: PanelView; index: number }

export type ExtensionReply = {
  state: State
  password: string | null
  panel: PanelView | null
  tracks: Track[]
  page: number
  more: boolean
}
