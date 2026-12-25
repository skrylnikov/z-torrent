import { Button, Checkbox, FileButton, Loader, Switch } from '@mantine/core'
import {
  Copy,
  Settings,
  Trash2,
  Puzzle,
  Upload,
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
  Play,
  RotateCw,
  PanelLeftOpen,
  PanelLeftClose,
  ChevronRight,
  ChevronLeft,
} from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { tr } from './language.js'

type Track = { has_cover: boolean; row: number; url: string; mime: string }

type PanelView = {
  title: string
  rows: { label: string; value: string; progress: number | null; media?: number }[]
}

type Package = {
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

function packageStatus(pkg: Package): string {
  if (!pkg.running) return tr('Остановлено', 'Stopped')
  if (pkg.automation === 'watch' && !pkg.options.folder)
    return tr('Выберите папку в настройках', 'Choose folder in settings')
  if (pkg.automation === 'cleaner') {
    if (!pkg.options.automatic) return tr('Предпросмотр', 'Preview')
    return pkg.options.rule.files
      ? tr('Автоочистка с удалением файлов', 'Automatic • deletes files')
      : tr('Автоочистка без удаления файлов', 'Automatic • keeps files')
  }
  return tr('Работает', 'Running')
}

type State = {
  sidebar: Slot[]
  external: boolean
  runtime: boolean
  packages: Package[]
  error?: string
}
type Request = (path: string, body?: BodyInit, signal?: AbortSignal) => Promise<Response>
const catalog = [
  {
    id: 'dev.ztorrent.transmission',
    title: 'Transmission RPC',
    description: () => 'Sonarr · Radarr · Lidarr',
    action: 'install_transmission',
  },
  {
    id: 'dev.ztorrent.media',
    title: 'Media Player',
    description: () => tr('Музыка и видео из торрентов', 'Play torrent audio and video'),
    action: 'install_media_player',
  },
  {
    id: 'dev.ztorrent.disk',
    title: 'Disk Analyzer',
    description: () =>
      tr('Объём данных по типам файлов и торрентам', 'Storage by file type and torrent'),
    action: 'install_disk_analyzer',
  },
  {
    id: 'dev.ztorrent.ratio',
    title: 'Ratio Monitor',
    description: () => tr('Рейтинг отдачи и трафик', 'Share ratios and traffic'),
    action: 'install_ratio_monitor',
  },
  {
    id: 'dev.ztorrent.dashboard',
    title: 'Torrent Dashboard',
    description: () => tr('Состояние и скорость загрузок', 'Transfer activity and speeds'),
    action: 'install_torrent_dashboard',
  },
  {
    id: 'dev.ztorrent.cleaner',
    title: 'Auto Cleaner',
    description: () => tr('Правила очистки завершённых раздач', 'Completed torrent cleanup rules'),
    action: 'install_auto_cleaner',
  },
  {
    id: 'dev.ztorrent.watch',
    title: 'Watch Folder',
    description: () => tr('Автоимпорт файлов .torrent', 'Import .torrent files automatically'),
    action: 'install_watch_folder',
  },
]

export type Playback = { id: string; tracks: Track[]; view: PanelView; index: number }

export function Extensions({
  request,
  play,
  stop,
}: {
  request: Request
  play: (next: Playback) => void
  stop: (id: string) => void
}): React.JSX.Element {
  const [state, set] = useState<State>()
  const [panel, show] = useState<{
    id: string
    view: PanelView
    tracks: Track[]
    page: number
    more: boolean
  }>()
  const [pending, setPending] = useState<string>()
  const [details, expand] = useState<string>()
  const [slow, setSlow] = useState(false)
  const busy = pending !== undefined
  useEffect(() => {
    if (!pending) return
    const timer = window.setTimeout(() => setSlow(true), 160)
    return () => clearTimeout(timer)
  }, [pending])
  const [message, report] = useState('')
  const [secret, reveal] = useState('')
  const revision = useRef(0)
  useEffect(() => {
    const controller = new AbortController()
    async function read(): Promise<void> {
      const current = revision.current
      try {
        const response = await request('extensions', undefined, controller.signal)
        const data = await response.json()
        if (current === revision.current) set(data)
      } catch (e) {
        if (!controller.signal.aborted) report(String(e))
      }
    }
    void read()
    const timer = setInterval(() => void read(), 5000)
    return () => {
      controller.abort()
      clearInterval(timer)
    }
  }, [])

  async function act(action: string, id?: string, options?: object, file?: File): Promise<void> {
    if (busy) return
    setPending(id ?? catalog.find((item) => item.action === action)?.id ?? action)
    revision.current++
    report('')
    reveal('')
    try {
      const response = await request(
        file ? 'extensions/package' : 'extensions',
        file || JSON.stringify({ action, id, ...options })
      )
      const data = await response.json()
      set(data.state)
      if (id && action === 'disable') stop(id)
      if (['remove', 'disable', 'cleaner'].includes(action) && details === id) expand(undefined)
      show(
        data.panel && id
          ? { id, view: data.panel, tracks: data.tracks, page: data.page, more: data.more }
          : undefined
      )
      if (data.password) {
        try {
          await navigator.clipboard.writeText(data.password)
          report(tr('Пароль скопирован', 'Password copied'))
        } catch {
          reveal(data.password)
        }
      }
    } catch (e) {
      report(String(e))
    } finally {
      revision.current++
      setPending(undefined)
      setSlow(false)
    }
  }

  return (
    <div className="extensions">
      <h2>{tr('Расширения', 'Extensions')}</h2>

      {secret && (
        <div className="setting">
          <input readOnly value={secret} onFocus={(event) => event.target.select()} />
          <Button type="button" size="xs" onClick={() => reveal('')}>
            {tr('Скрыть', 'Hide')}
          </Button>
        </div>
      )}
      {state?.external ? (
        <p>{tr('Управляется переменными окружения', 'Managed by environment variables')}</p>
      ) : state?.error ? (
        <p role="alert">{state.error}</p>
      ) : (
        state && (
          <>
            <div className="setting runtime-row">
              <span>
                Extension Runtime ·{' '}
                {state.runtime
                  ? tr('установлен', 'installed')
                  : tr('не установлен', 'not installed')}
              </span>
              {!state.packages.length && (
                <Button
                  type="button"
                  size="xs"
                  variant="subtle"
                  loading={slow && pending?.endsWith('_runtime')}
                  disabled={slow && busy}
                  onClick={() => void act(state.runtime ? 'remove_runtime' : 'install_runtime')}
                >
                  {state.runtime ? tr('Удалить', 'Remove') : tr('Установить', 'Install')}
                </Button>
              )}
            </div>
            {[
              ...catalog.map((item) => item.id),
              ...state.packages
                .filter((pkg) => !catalog.some((item) => item.id === pkg.id))
                .map((pkg) => pkg.id),
            ].map((id) => {
              const pkg = state.packages.find((pkg) => pkg.id === id)
              const item = catalog.find((item) => item.id === id)
              const loading = slow && pending === id
              const status = loading
                ? tr('Подождите…', 'Working…')
                : pkg
                  ? packageStatus(pkg)
                  : item?.description()
              return (
                <article key={id} aria-busy={loading}>
                  <div className="extension-heading">
                    <div className="extension-label">
                      <strong>{item?.title ?? id}</strong>
                      <span key={status} role="status" title={status}>
                        {loading ? <Loader size={12} /> : pkg?.running && <i />}
                        {status}
                      </span>
                    </div>
                    {pkg && (!pkg.panel || pkg.automation) && (
                      <Button
                        type="button"
                        size="xs"
                        variant="subtle"
                        aria-expanded={details === id}
                        aria-label={tr('Параметры расширения', 'Extension settings')}
                        onClick={() => expand(details === id ? undefined : id)}
                      >
                        <Settings size={16} />
                      </Button>
                    )}
                    {pkg && !pkg.enabled && (
                      <Button
                        type="button"
                        size="xs"
                        className="extension-remove"
                        aria-label={tr('Удалить', 'Remove')}
                        color="red"
                        variant="subtle"
                        disabled={slow && busy}
                        onClick={() => {
                          if (
                            confirm(
                              tr(
                                'Удалить расширение и его настройки?',
                                'Remove extension and its settings?'
                              )
                            )
                          )
                            void act('remove', pkg.id)
                        }}
                      >
                        <Trash2 size={15} />
                        <span>{tr('Удалить', 'Remove')}</span>
                      </Button>
                    )}

                    <Button
                      type="button"
                      className="extension-primary"
                      size="xs"
                      variant={pkg?.enabled ? 'light' : 'filled'}
                      disabled={busy && slow}
                      onClick={() =>
                        pkg
                          ? void act(pkg.enabled ? 'disable' : 'enable', id)
                          : item && void act(item.action)
                      }
                    >
                      {pkg
                        ? pkg.enabled
                          ? tr('Отключить', 'Disable')
                          : tr('Включить', 'Enable')
                        : tr('Установить', 'Install')}
                    </Button>
                  </div>
                  {pkg && (
                    <>
                      {pkg.running &&
                        pkg.panel &&
                        !state.sidebar.some((s) => s.package === pkg.id) && (
                          <>
                            <Button
                              type="button"
                              size="xs"
                              variant="light"
                              disabled={slow && busy}
                              onClick={() =>
                                void act('panel', pkg.id, { language: tr('ru', 'en') })
                              }
                            >
                              {panel?.id === pkg.id
                                ? tr('Обновить панель', 'Refresh panel')
                                : tr('Открыть панель', 'Open panel')}
                            </Button>
                            {panel?.id === pkg.id && (
                              <div className="guest-panel">
                                <strong>{panel.view.title}</strong>
                                {(panel.more || panel.page > 0) && (
                                  <div className="extension-actions">
                                    <Button
                                      type="button"
                                      size="xs"
                                      disabled={busy || panel.page === 0}
                                      onClick={() =>
                                        void act('panel', pkg.id, {
                                          language: tr('ru', 'en'),
                                          page: panel.page - 1,
                                        })
                                      }
                                    >
                                      {tr('Назад', 'Previous')}
                                    </Button>
                                    <span>{panel.page + 1}</span>
                                    <Button
                                      type="button"
                                      size="xs"
                                      disabled={busy || !panel.more}
                                      onClick={() =>
                                        void act('panel', pkg.id, {
                                          language: tr('ru', 'en'),
                                          page: panel.page + 1,
                                        })
                                      }
                                    >
                                      {tr('Далее', 'Next')}
                                    </Button>
                                  </div>
                                )}
                                <div className="media-player">
                                  {panel.tracks.map((track, index) => (
                                    <button
                                      type="button"
                                      key={track.url}
                                      onClick={() => play({ ...panel, index })}
                                    >
                                      <span>▶</span>
                                      <span>{panel.view.rows[track.row].label}</span>
                                      <small>{panel.view.rows[track.row].value}</small>
                                    </button>
                                  ))}
                                </div>
                                {panel.view.rows.map(
                                  (row, index) =>
                                    row.media === undefined && (
                                      <div key={index}>
                                        <div className="setting">
                                          <span>{row.label}</span>
                                          <span>{row.value}</span>
                                        </div>
                                        {row.progress !== null && (
                                          <progress
                                            aria-label={row.label}
                                            value={row.progress}
                                            max={100}
                                          />
                                        )}
                                      </div>
                                    )
                                )}
                              </div>
                            )}
                          </>
                        )}
                      {pkg.error && <p role="alert">{pkg.error}</p>}
                      {details === id && pkg.automation === 'cleaner' && (
                        <Cleaner
                          pkg={pkg}
                          busy={busy}
                          save={(options) => act('cleaner', id, options)}
                        />
                      )}
                      {details === id && pkg.automation === 'watch' && (
                        <div className="extension-options">
                          <p>
                            {tr(
                              'Файлы .torrent в папке сервера автоматически запускают загрузки. Используйте доверенную папку.',
                              'Files ending in .torrent start downloads automatically. Use a trusted folder.'
                            )}
                          </p>
                          <div className="setting">
                            <strong>{pkg.options.folder || 'ZT_DATA/watch'}</strong>
                            <Button
                              type="button"
                              size="xs"
                              disabled={busy}
                              onClick={() =>
                                void act('watch_inbox', id, { active: !pkg.options.folder })
                              }
                            >
                              {pkg.options.folder
                                ? tr('Отключить папку', 'Disconnect folder')
                                : tr('Подключить папку', 'Connect folder')}
                            </Button>
                          </div>
                        </div>
                      )}
                      {!pkg.panel && details === id && (
                        <div className="extension-options">
                          <div className="setting">
                            <span>
                              127.0.0.1:{pkg.port}
                              {pkg.route} · {tr('Логин', 'Username')} ztorrent
                            </span>
                            <Button
                              type="button"
                              size="xs"
                              variant="subtle"
                              leftSection={<Copy size={14} />}
                              disabled={slow && busy}
                              onClick={() => void act('password', id)}
                            >
                              {tr('Скопировать пароль', 'Copy password')}
                            </Button>
                          </div>
                          {!pkg.enabled && (
                            <Options
                              key={pkg.port}
                              pkg={pkg}
                              busy={busy}
                              save={(options) => act('configure', id, options)}
                            />
                          )}
                        </div>
                      )}
                    </>
                  )}
                </article>
              )
            })}
            <p>
              {tr(
                'Расширения видят все загрузки и пути к файлам. Изменения применяются сразу.',
                'Extensions can read all downloads and file paths. Changes apply immediately.'
              )}
            </p>
            <p>
              {tr(
                'При первой установке Runtime загрузится автоматически.',
                'The first install also downloads the runtime.'
              )}
            </p>
            <FileButton
              accept=".zext"
              onChange={(file) => {
                if (file) void act('import', undefined, undefined, file)
              }}
            >
              {(props) => (
                <Button
                  {...props}
                  loading={slow && pending === 'import'}
                  type="button"
                  disabled={slow && busy}
                  size="xs"
                  variant="light"
                  leftSection={<Upload size={14} />}
                >
                  {tr('Установить из .zext', 'Install from .zext')}
                </Button>
              )}
            </FileButton>
          </>
        )
      )}
      {message && <p role="status">{message}</p>}
    </div>
  )
}

function Cleaner({
  pkg,
  busy,
  save,
}: {
  pkg: Package
  busy: boolean
  save: (options: object) => Promise<void>
}): React.JSX.Element {
  const { rule } = pkg.options
  const [ratio, setRatio] = useState((rule.ratio / 100).toFixed(2))
  const [ratioEnabled, toggleRatio] = useState(rule.ratio_enabled)
  const [hoursEnabled, toggleHours] = useState(rule.hours_enabled)
  const [hours, setHours] = useState(rule.hours.toString())
  const [any, setAny] = useState(rule.any)
  const [automatic, setAutomatic] = useState(pkg.options.automatic)
  const [files, setFiles] = useState(rule.files)
  const r = ratio.trim().replace(',', '.')
  const h = hours.trim()
  const ratioValid = /^\d+(?:\.\d{1,2})?$/.test(r) && Number(r) > 0 && Number(r) <= 10000
  const hoursValid = /^\d+$/.test(h) && Number(h) > 0 && Number(h) <= 876000
  const valid =
    (ratioEnabled || hoursEnabled) && (!ratioEnabled || ratioValid) && (!hoursEnabled || hoursValid)
  const apply = (): void => {
    if (
      (files || automatic) &&
      !confirm(
        files
          ? tr(
              'При автоочистке файлы подходящих торрентов будут безвозвратно удалены. Подтвердить настройку?',
              'Automatic cleanup permanently deletes matching files. Confirm this setting?'
            )
          : tr(
              'Автоматически удалять подходящие торренты из списка?',
              'Automatically remove matching torrents from the list?'
            )
      )
    )
      return
    void save({
      automatic,
      confirmed: files,
      rule: {
        ratio: ratioValid ? Math.round(Number(r) * 100) : rule.ratio,
        ratio_enabled: ratioEnabled,
        hours: hoursValid ? Number(h) : rule.hours,
        hours_enabled: hoursEnabled,
        any,
        files,
      },
    })
  }
  return (
    <div className="extension-options">
      <p>
        {tr(
          'Только полностью скачанные торренты. Выберите условия очистки.',
          'Only fully downloaded torrents. Select cleanup rules.'
        )}
      </p>
      <div className="setting">
        <Checkbox
          checked={ratioEnabled}
          onChange={(e) => toggleRatio(e.currentTarget.checked)}
          label={tr('Рейтинг ≥', 'Ratio ≥')}
        />
        <input
          aria-label={tr('Минимальный рейтинг', 'Minimum ratio')}
          style={{ width: 96 }}
          inputMode="decimal"
          disabled={!ratioEnabled}
          value={ratio}
          onChange={(e) => setRatio(e.target.value)}
        />
      </div>
      <div className="setting">
        <Checkbox
          checked={hoursEnabled}
          onChange={(e) => toggleHours(e.currentTarget.checked)}
          label={tr('Часы раздачи ≥', 'Seed hours ≥')}
        />
        <input
          aria-label={tr('Минимум часов раздачи', 'Minimum seed hours')}
          style={{ width: 96 }}
          inputMode="numeric"
          disabled={!hoursEnabled}
          value={hours}
          onChange={(e) => setHours(e.target.value)}
        />
      </div>
      <Checkbox
        my="xs"
        disabled={!hoursEnabled || !ratioEnabled}
        checked={any}
        onChange={(e) => setAny(e.currentTarget.checked)}
        label={tr('Любое условие (по умолчанию все)', 'Match any rule (default: all)')}
      />
      <Checkbox
        my="xs"
        checked={files}
        onChange={(e) => setFiles(e.currentTarget.checked)}
        label={tr('Удалять файлы с диска', 'Delete files from disk')}
      />
      <Checkbox
        my="xs"
        checked={automatic}
        disabled={!pkg.enabled}
        onChange={(e) => setAutomatic(e.currentTarget.checked)}
        label={tr('Применять автоматически', 'Apply automatically')}
      />
      {!valid && (
        <p role="alert">
          {!hoursEnabled && !ratioEnabled
            ? tr('Выберите хотя бы одно условие', 'Select at least one rule')
            : tr(
                'Укажите рейтинг 0,01–10000 или часы 1–876000',
                'Set ratio 0.01–10000 or hours 1–876000'
              )}
        </p>
      )}
      <div className="setting">
        <span>
          {pkg.options.automatic
            ? tr('Автоочистка активна', 'Automatic cleanup active')
            : tr('Предпросмотр', 'Preview')}
        </span>
        <Button size="xs" type="button" disabled={busy || !valid} onClick={apply}>
          {tr('Сохранить', 'Save')}
        </Button>
      </div>
    </div>
  )
}

function Options({
  pkg,
  busy,
  save,
}: {
  pkg: Package
  busy: boolean
  save: (options: object) => Promise<void>
}): React.JSX.Element {
  const [port, change] = useState(String(pkg.port))
  const configure = (writable: boolean, remove: boolean, value = pkg.port): Promise<void> =>
    save({ port: value, writable, delete: remove })
  return (
    <>
      <div className="setting">
        <label htmlFor={pkg.id}>{tr('Порт RPC', 'RPC port')}</label>
        <input
          id={pkg.id}
          type="number"
          value={port}
          onChange={(event) => change(event.target.value)}
        />
        <Button
          type="button"
          size="compact-xs"
          variant="subtle"
          disabled={
            busy ||
            Number(port) === pkg.port ||
            !/^\d+$/.test(port) ||
            Number(port) < 1024 ||
            Number(port) > 65535
          }
          onClick={() => void configure(pkg.writable, pkg.delete, Number(port))}
        >
          {tr('Сохранить', 'Save')}
        </Button>
      </div>
      {pkg.can_write && (
        <div className="setting">
          <span>{tr('Управление загрузками', 'Manage downloads')}</span>
          <Switch
            aria-label={tr('Управление загрузками', 'Manage downloads')}
            size="sm"
            checked={pkg.writable}
            disabled={busy}
            onChange={(e) => void configure(e.currentTarget.checked, false)}
          />
        </div>
      )}
      {pkg.can_delete && pkg.writable && (
        <div className="setting">
          <span>{tr('Разрешить удаление файлов с диска', 'Allow deleting files from disk')}</span>
          <Switch
            aria-label={tr('Разрешить удаление файлов с диска', 'Allow deleting files from disk')}
            size="sm"
            checked={pkg.delete}
            disabled={busy}
            onChange={(e) => void configure(true, e.currentTarget.checked)}
          />
        </div>
      )}
    </>
  )
}

export function Player({
  session,
  close,
}: {
  session: Playback
  close: () => void
}): React.JSX.Element {
  const { tracks, view, index } = session
  const [failed, fail] = useState(false)
  const [collapsed, collapse] = useState(false)
  const [position, select] = useState(index)
  const source = tracks[position]
  const Media = source.mime.startsWith('video/') ? 'video' : 'audio'
  function skip(delta: number): void {
    if (position + delta < 0 || position + delta >= tracks.length) return
    fail(false)
    select(position + delta)
  }
  return (
    <div className={Media === 'audio' ? 'playback-dock sound-bar' : 'playback-dock'}>
      <div>
        <strong>{view.rows[source.row].label}</strong>
        <button title={tr('Предыдущий', 'Previous')} disabled={!position} onClick={() => skip(-1)}>
          ‹
        </button>
        <button
          title={tr('Следующий', 'Next')}
          disabled={position + 1 === tracks.length}
          onClick={() => skip(1)}
        >
          ›
        </button>
        <button
          title={collapsed ? tr('Развернуть', 'Expand') : tr('Свернуть', 'Collapse')}
          onClick={() => collapse(!collapsed)}
        >
          {collapsed ? '＋' : '−'}
        </button>
        <button title={tr('Закрыть плеер', 'Close player')} onClick={close}>
          ×
        </button>
      </div>
      <Media
        hidden={collapsed}
        key={source.url}
        src={source.url}
        controls
        playsInline
        autoPlay
        onError={() => fail(true)}
        onEnded={() => skip(1)}
      />
      {failed && (
        <p role="alert">
          {tr(
            'Проверьте доступность файла и поддержку кодека.',
            'Check file availability and codec support.'
          )}
        </p>
      )}
    </div>
  )
}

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

type LibraryResult = {
  panel: PanelView
  tracks: Track[]
  page: number
  more: boolean
}
export function SectionView({
  slot,
  request,
  play,
  title,
  compact,
  toggle,
  query,
  searchBox,
  updatePlaylist,
}: {
  updatePlaylist: React.Dispatch<React.SetStateAction<Playback | undefined>>
  slot: Slot
  request: Request
  play: (next: Playback) => void
  title: string
  compact: boolean
  toggle: () => void
  query: string
  searchBox: React.ReactNode
}): React.JSX.Element {
  const kind = slot.section.view
  const Icon = sectionIcons[slot.section.icon]
  const [page, go] = useState(0)
  const [version, refresh] = useState(0)
  const [result, set] = useState<LibraryResult>()
  const [error, report] = useState('')
  const end = useRef<HTMLDivElement>(null)
  const id = slot.package
  const section = slot.section.id
  const language = tr('ru', 'en')
  useEffect(() => {
    const controller = new AbortController()
    if (page === 0) set(undefined)
    report('')
    void request(
      'extensions',
      JSON.stringify({ action: 'panel', id, section, language, page }),
      controller.signal
    )
      .then((response) => response.json())
      .then((data: LibraryResult) => {
        if (controller.signal.aborted) return
        set((old) => {
          if (!old || page === 0) return data
          const existing = new Set(old.tracks.map((t) => t.url))
          const added = data.tracks
            .filter((t) => !existing.has(t.url))
            .map((t) => ({ ...t, row: t.row + old.panel.rows.length }))
          return {
            ...data,
            tracks: [...old.tracks, ...added],
            panel: { ...data.panel, rows: [...old.panel.rows, ...data.panel.rows] },
          }
        })
      })
      .catch((e) => {
        if (!controller.signal.aborted) report(String(e))
      })
    return () => controller.abort()
  }, [page, version, language, id, section])
  useEffect(() => {
    if (!end.current || !result?.more || result.page !== page || error) return
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) go(page + 1)
      },
      { root: end.current.parentElement, rootMargin: '320px' }
    )
    observer.observe(end.current)
    return () => observer.disconnect()
  }, [page, result, error])
  useEffect(() => {
    if (!result || kind !== 'audio') return
    updatePlaylist((old) => {
      if (
        !old ||
        old.id !== id ||
        result.tracks.length <= old.tracks.length ||
        !old.tracks.every((track, i) => track.url === result.tracks[i].url)
      )
        return old
      return { ...old, tracks: result.tracks, view: result.panel }
    })
  }, [result, kind, id, updatePlaylist])
  const entries = result?.tracks
    .map((track, index) => ({ track, index, row: result.panel.rows[track.row] }))
    .filter(({ row }) => row.label.toLowerCase().includes(query.trim().toLowerCase()))
  return (
    <>
      <header>
        <button onClick={toggle} title={tr('Боковая панель', 'Sidebar')}>
          {compact ? <PanelLeftOpen /> : <PanelLeftClose />}
        </button>
        <h1>{title}</h1>
        {searchBox}
        <button
          title={tr('Обновить', 'Refresh')}
          onClick={() => {
            go(0)
            refresh((v) => v + 1)
          }}
        >
          <RotateCw />
        </button>
      </header>
      {kind === 'panel' ? (
        <div className="section-rows">
          {error || (!result && tr('Загрузка…', 'Loading…'))}
          {result?.panel.rows.map((row, i) => (
            <div key={i}>
              <div className="setting">
                <span>{row.label}</span>
                <strong>{row.value}</strong>
              </div>
              {row.progress != null && (
                <progress aria-label={row.label} value={row.progress} max={100} />
              )}
            </div>
          ))}
        </div>
      ) : (
        <div className={'library ' + kind}>
          {error || (!result && tr('Загрузка…', 'Loading…'))}
          {entries?.length === 0 && (
            <p>
              {query
                ? tr('Нет совпадений', 'No matches')
                : tr(
                    'Добавьте торрент с медиафайлами и обновите список.',
                    'Add a media torrent and refresh the list.'
                  )}
            </p>
          )}
          {result &&
            entries?.map(({ track, row, index }) => (
              <button
                type="button"
                className="media-card"
                key={track.url}
                title={row.label}
                onClick={() => play({ id, tracks: result.tracks, view: result.panel, index })}
              >
                <span
                  className="artwork"
                  style={{
                    backgroundColor: ['#30536b', '#674655', '#385e5c', '#514e7c'][index % 4],
                  }}
                >
                  <Icon size={42} />
                  {track.has_cover && (
                    <img
                      alt=""
                      loading="lazy"
                      src={track.url + '/cover'}
                      onError={(e) => {
                        e.currentTarget.hidden = true
                      }}
                    />
                  )}
                  <span>
                    <Play size={16} fill="currentColor" />
                  </span>
                </span>
                <strong>{row.label.replace(/\.[^.]+$/, '').replaceAll('.', ' ')}</strong>
                <small>
                  {row.label.split('.').pop()?.toUpperCase()} · {row.value}
                </small>
              </button>
            ))}
          <div ref={end} className="library-end">
            {result && page > result.page && !error ? tr('Загрузка…', 'Loading…') : null}
          </div>
        </div>
      )}
    </>
  )
}
