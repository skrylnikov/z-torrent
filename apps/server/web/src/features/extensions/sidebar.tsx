import {
  Puzzle,
  Clapperboard,
  BrushCleaning,
  LayoutDashboard,
  ChartPie,
  TrendingUp,
  FolderInput,
  List,
  ChartNoAxesCombined,
  Folder,
  Star,
  Music,
} from 'lucide-react'
import { tr } from '../../language.js'

export const sectionIcons = {
  film: Clapperboard,
  brush_cleaning: BrushCleaning,
  layout_dashboard: LayoutDashboard,
  chart_pie: ChartPie,
  trending_up: TrendingUp,
  folder_input: FolderInput,
  music: Music,
  list: List,
  chart: ChartNoAxesCombined,
  folder: Folder,
  star: Star,
  puzzle: Puzzle,
}
export type Slot = {
  package: string
  section: {
    id: string
    title: { en: string; ru?: string }
    icon: keyof typeof sectionIcons
    view: 'video' | 'audio' | 'panel'
  }
}
export function slotKey(slot: Slot): string {
  return slot.package + '/' + slot.section.id
}
export function slotTitle(slot: Slot): string {
  const { en, ru } = slot.section.title
  return tr(ru ?? en, en)
}
