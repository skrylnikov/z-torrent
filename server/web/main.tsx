import '@mantine/core/styles.css'
import {
  Button,
  FileButton,
  MantineProvider,
  Modal,
  PasswordInput,
  Progress,
  TextInput,
} from '@mantine/core'
import { useStore } from '@nanostores/react'
import {
  ChartNoAxesCombined,
  ArrowDown,
  ArrowUp,
  Copy,
  Folder,
  Inbox,
  LogOut,
  PanelLeftClose,
  PanelLeftOpen,
  Pause,
  Play,
  Plus,
  Search,
  Settings,
  X,
} from 'lucide-react'
import { atom } from 'nanostores'
import { useState, useEffect } from 'react'
import { createRoot } from 'react-dom/client'

import {
  Extensions,
  SectionView,
  sectionIcons,
  slotKey,
  slotTitle,
  type Slot,
  Player,
  type Playback,
} from './extensions.js'
import { changeLanguage, language, tr } from './language.js'
import { bytes, Statistics, Inspector, Preferences, status } from './panels.js'
import type { Row, Info, Config, Settings as Prefs } from './panels.js'
import './style.css'

const queue = atom<{
  statistics: [[number, number], [number, number][]]
  rows: Row[]
  nodes: number | null
  port: number
} | null>(null)
const icons = [Inbox, ArrowDown, ArrowUp, Pause, ChartNoAxesCombined]
function category(r: Row): number {
  return r.paused ? 3 : r.finished ? 2 : 1
}

function App(): React.JSX.Element {
  const [slots, setSlots] = useState<Slot[]>([])
  const filters = [
    tr('Все торренты', 'All torrents'),
    tr('Загрузки', 'Downloads'),
    tr('Раздачи', 'Seeding'),
    tr('На паузе', 'Paused'),
    tr('Статистика', 'Statistics'),
  ]
  const currentLanguage = useStore(language)
  const data = useStore(queue)
  const [password, setPassword] = useState('')
  const [key, setKey] = useState('')
  const [error, setError] = useState('')
  const [offline, setOffline] = useState(false)
  const [magnets, setMagnets] = useState(0)
  const [pending, setPending] = useState(0)
  const [filter, setFilter] = useState<number | string>(0)
  const activeSlot = slots.find((slot) => slotKey(slot) === filter)
  const [search, setSearch] = useState('')
  const [uri, setUri] = useState('')
  const [adding, setAdding] = useState(false)
  const [remove, setRemove] = useState<Row | null>(null)
  const [revision, refresh] = useState(0)
  const [filesView, showFiles] = useState(false)
  const [selected, select] = useState('')
  const [details, inspect] = useState<{ id: string; info: Info } | null>(null)
  const [compact, collapse] = useState(innerWidth < 800)
  const [prefs, settings] = useState(false)
  const [folder, openFolder] = useState(false)
  const [config, configure] = useState<Config | null>(null)
  const [playing, play] = useState<Playback>()
  function logout(): void {
    play(undefined)
    setSlots([])
    setFilter(0)
    queue.set(null)
    setKey('')
    setPassword('')
    select('')
    inspect(null)
    configure(null)
    settings(false)
    setRemove(null)
    setAdding(false)
    openFolder(false)
    setSearch('')
    setUri('')
    setError('')
    setOffline(false)
  }
  async function request(path: string, body?: BodyInit, signal?: AbortSignal): Promise<Response> {
    const res = await fetch('/api/' + path, {
      method: body === undefined ? 'GET' : 'POST',
      headers: {
        'Accept-Language': language.get(),
        Authorization: 'Bearer ' + key,
        ...(path === 'settings' && body ? { 'Content-Type': 'application/json' } : {}),
      },
      body,
      signal,
    })
    if (res.status === 401) {
      logout()
      throw Error(tr('Неверный пароль', 'Incorrect password'))
    }
    if (!res.ok) throw Error((await res.text()) || tr('Ошибка сервера', 'Server error'))
    return res
  }
  async function download(index: number, path: string): Promise<void> {
    const name = path.split(/[\\/]/).pop() || 'download'
    try {
      const picker = (
        window as Window & {
          showSaveFilePicker?: (options: { suggestedName: string }) => Promise<FileSystemFileHandle>
        }
      ).showSaveFilePicker
      const handle = picker ? await picker.call(window, { suggestedName: name }) : null
      const response = await request('torrents/' + selected + '/files/' + index)
      if (handle && response.body) {
        await response.body.pipeTo(await handle.createWritable())
      } else {
        const link = document.createElement('a')
        link.href = URL.createObjectURL(await response.blob())
        link.download = name
        link.click()
        setTimeout(() => URL.revokeObjectURL(link.href), 60000)
      }
    } catch (e) {
      if (!(e instanceof DOMException && e.name === 'AbortError')) setError(String(e))
    }
  }
  async function configLoad(): Promise<void> {
    configure(await (await request('settings')).json())
  }
  useEffect(() => {
    if (!key) return
    const controller = new AbortController()
    const { signal } = controller
    let timer: number
    async function poll(): Promise<void> {
      try {
        const value = await (await request('torrents', undefined, signal)).json()
        if (signal.aborted) return
        if (!queue.get() || offline) await configLoad()
        if (signal.aborted) return
        if (value.sidebar != null) {
          const next: Slot[] = value.sidebar
          setSlots(next)
          setFilter((old) =>
            typeof old === 'string' && !next.some((slot) => slotKey(slot) === old) ? 0 : old
          )
        }
        queue.set(value)
        setOffline(false)
        if (selected && value.rows.some((r: Row) => r.id === selected)) {
          const info = await (await request('torrents/' + selected, undefined, signal)).json()
          if (!signal.aborted) inspect({ id: selected, info })
        } else if (selected) select('')
      } catch (e) {
        if (!signal.aborted) {
          if (!queue.get()) {
            setKey('')
            setError(String(e))
          } else setOffline(true)
        }
      }
      if (!signal.aborted) timer = window.setTimeout(poll, 1000)
    }
    void poll()
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [key, revision, selected, offline, currentLanguage])
  async function act(path: string, body: BodyInit = ''): Promise<void> {
    if (path === 'magnet') setMagnets((n) => n + 1)
    setPending((n) => n + 1)
    setRemove(null)
    setAdding(false)
    try {
      await request('torrents/' + path, body)
      setUri('')
      refresh((n) => n + 1)
    } catch (e) {
      setError(String(e))
    } finally {
      if (path === 'magnet') setMagnets((n) => n - 1)
      setPending((n) => n - 1)
    }
  }
  useEffect(() => {
    function onPaste(event: ClipboardEvent): void {
      if (
        !data ||
        typeof filter === 'string' ||
        filter >= 4 ||
        prefs ||
        adding ||
        remove ||
        folder ||
        event.target instanceof HTMLInputElement
      )
        return
      const value = event.clipboardData?.getData('text/plain').trim() ?? ''
      if (value.startsWith('magnet:?')) {
        event.preventDefault()
        setUri(value)
        setAdding(true)
      }
    }
    window.addEventListener('paste', onPaste)
    return () => window.removeEventListener('paste', onPaste)
  }, [data, filter, prefs, adding, remove, folder])
  async function paste(): Promise<void> {
    let text = ''
    try {
      text = (await navigator.clipboard.readText()).trim()
    } catch {}
    if (text.startsWith('magnet:?')) await act('magnet', text)
    else setAdding(true)
  }
  async function save(p: Prefs): Promise<void> {
    try {
      await request('settings', JSON.stringify(p))
      await configLoad()
      settings(false)
      setError('')
    } catch (e) {
      setError(String(e))
    }
  }
  if (!data || !config)
    return (
      <main className="login">
        <h1>Z-Torrent</h1>
        <Button
          variant="subtle"
          onClick={() => changeLanguage(currentLanguage === 'ru' ? 'en' : 'ru')}
        >
          {tr('English', 'Русский')}
        </Button>
        <form
          onSubmit={(e) => {
            e.preventDefault()
            setError('')
            setKey(password)
          }}
        >
          <PasswordInput
            required
            autoComplete="current-password"
            label={tr('Пароль сервера', 'Server password')}
            value={password}
            onChange={(e) => setPassword(e.currentTarget.value)}
            error={error}
          />
          <Button mt="lg" radius="xl" fullWidth type="submit" loading={!!key}>
            {tr('Войти', 'Sign in')}
          </Button>
        </form>
      </main>
    )
  const rows = data.rows
  const shown = rows
    .filter(
      (r) =>
        (!filter || category(r) === filter) && r.name.toLowerCase().includes(search.toLowerCase())
    )
    .reverse()
  const row = shown.find((r) => r.id === selected)
  const searchBox = (
    <TextInput
      size="xs"
      radius="md"
      leftSection={<Search />}
      placeholder={tr('Поиск', 'Search')}
      value={search}
      onChange={(e) => setSearch(e.currentTarget.value)}
    />
  )
  const accent = config.prefs.accent
  const changed = (
    ['port', 'dht', 'utp', 'web_seeds', 'pex', 'trackers', 'auto_forward'] as const
  ).some((k) => config.prefs[k] !== config.running[k])
  return (
    <main
      style={{ '--accent': accent } as React.CSSProperties}
      className={compact ? 'compact' : ''}
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault()
        for (const f of e.dataTransfer.files) if (f.name.endsWith('.torrent')) void act('file', f)
      }}
    >
      <aside>
        {!compact && (
          <>
            {searchBox}
            <b>Z-Torrent</b>
          </>
        )}
        {filters.map((name, i) => {
          const Icon = icons[i]
          const count = i ? rows.filter((r) => category(r) === i).length : rows.length
          return (
            <button
              key={i}
              title={i >= 4 ? name : name + ' · ' + count}
              className={!prefs && filter === i ? 'active' : ''}
              onClick={() => {
                setFilter(i)
                settings(false)
                if (innerWidth < 650) collapse(true)
              }}
            >
              <Icon />
              {!compact && (
                <>
                  {name}
                  {i < 4 && <span>{count}</span>}
                </>
              )}
            </button>
          )
        })}
        {slots.map((slot) => {
          const name = slotTitle(slot)
          const Icon = sectionIcons[slot.section.icon]
          const key = slotKey(slot)
          return (
            <button
              key={key}
              title={name}
              className={!prefs && filter === key ? 'active' : ''}
              onClick={() => {
                setFilter(key)
                settings(false)
                if (innerWidth < 650) collapse(true)
              }}
            >
              <Icon />
              {!compact && name}
            </button>
          )
        })}
        <div className="space" />
        <button
          className={prefs ? 'active' : ''}
          title={tr('Настройки', 'Settings')}
          onClick={() => {
            settings(true)
            if (innerWidth < 650) collapse(true)
            void configLoad().catch((e) => setError(String(e)))
          }}
        >
          <Settings />
          {!compact && tr('Настройки', 'Settings')}
        </button>
        <button title={tr('Папка загрузок', 'Download folder')} onClick={() => openFolder(true)}>
          <Folder />
          {!compact && tr('Папка загрузок', 'Download folder')}
        </button>
        <button title={tr('Выйти', 'Sign out')} disabled={pending > 0} onClick={logout}>
          <LogOut />
          {!compact && tr('Выйти', 'Sign out')}
        </button>
      </aside>
      <section className="pane">
        {error && (
          <div role="alert">
            {error}
            <button onClick={() => setError('')}>
              <X />
            </button>
          </div>
        )}
        {prefs ? (
          <Preferences
            extensions={
              <Extensions
                request={request}
                play={play}
                stop={(id) => play((old) => (old?.id === id ? undefined : old))}
              />
            }
            language={currentLanguage}
            onLanguageChange={(next) => {
              changeLanguage(next)
              setError('')
              void configLoad().catch((e) => setError(String(e)))
            }}
            config={config}
            save={save}
            close={() => settings(false)}
            probe={async () => (await (await request('probe', '')).json()).join(' · ')}
          />
        ) : activeSlot ? (
          <SectionView
            updatePlaylist={play}
            key={slotKey(activeSlot) + currentLanguage}
            slot={activeSlot}
            request={request}
            play={play}
            title={slotTitle(activeSlot)}
            compact={compact}
            toggle={() => collapse(!compact)}
            query={search}
            searchBox={compact ? searchBox : null}
          />
        ) : filter === 4 ? (
          <Statistics totals={data.statistics[0]} samples={data.statistics[1]} />
        ) : (
          <>
            <header>
              <button
                title={
                  compact
                    ? tr('Развернуть меню', 'Expand menu')
                    : tr('Свернуть меню', 'Collapse menu')
                }
                onClick={() => collapse(!compact)}
              >
                {compact ? <PanelLeftOpen /> : <PanelLeftClose />}
              </button>
              <h1>{filters[typeof filter === 'number' ? filter : 0]}</h1>
              {compact && searchBox}
              <button title={tr('Magnet из буфера', 'Paste magnet')} onClick={() => void paste()}>
                <Copy />
                {!compact && <span>{tr('Magnet из буфера', 'Paste magnet')}</span>}
              </button>
              <FileButton
                multiple
                accept=".torrent"
                onChange={(files) => {
                  for (const file of files) void act('file', file)
                }}
              >
                {(props) => (
                  <Button
                    color={accent}
                    radius="xl"
                    size="xs"
                    title={tr('Добавить', 'Add')}
                    leftSection={<Plus />}
                    {...props}
                  >
                    {tr('Добавить', 'Add')}
                  </Button>
                )}
              </FileButton>
            </header>
            {magnets > 0 && (
              <p>
                {tr('Получение метаданных…', 'Fetching metadata…')} {magnets}
              </p>
            )}
            {changed && (
              <p>
                {tr(
                  'Сетевые настройки изменятся после перезапуска сервера.',
                  'Network settings will change after the server restarts.'
                )}
              </p>
            )}
            <div className="queue">
              {!shown.length && (
                <div className="empty">
                  <Inbox size={42} />
                  <h2>
                    {rows.length
                      ? tr('Ничего не найдено', 'No matches')
                      : tr('Нет загрузок', 'No downloads')}
                  </h2>
                  {rows.length
                    ? tr(
                        'Измените запрос или выберите другую категорию.',
                        'Change your search or select another category.'
                      )
                    : tr(
                        'Выберите .torrent или добавьте magnet-ссылку из буфера.',
                        'Choose a .torrent file or paste a magnet link.'
                      )}
                </div>
              )}
              {shown.map((r) => {
                const percent = r.finished ? 100 : (100 * r.done) / Math.max(1, r.size)
                return (
                  <article key={r.id} className={selected === r.id ? 'active' : ''}>
                    <div
                      role="button"
                      tabIndex={0}
                      className="details"
                      onDoubleClick={() => {
                        showFiles(true)
                        select(r.id)
                      }}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') select(r.id)
                      }}
                      onClick={() => {
                        showFiles(false)
                        select(r.id)
                      }}
                    >
                      <div className="line">
                        <strong title={r.name}>{r.name}</strong>
                        <span
                          style={{
                            color: r.error
                              ? '#b22d29'
                              : r.paused || (!r.peers && !r.known)
                                ? '#596678'
                                : accent,
                          }}
                        >
                          {status(r)}
                        </span>
                      </div>
                      <div className="stats">
                        <strong>
                          {!r.finished &&
                            percent.toFixed(1) + '% · ' + bytes(r.done) + tr(' из ', ' of ')}
                          {bytes(r.size)}
                        </strong>
                        {!r.paused && (
                          <span>
                            {tr('Пиры', 'Peers')} {r.peers} {tr('· Сиды', '· Seeds')} {r.seeds}
                          </span>
                        )}
                        <span>
                          ↓ {bytes(r.down)}
                          {tr('/с', '/s')}
                        </span>
                        <span>
                          ↑ {bytes(r.up)}
                          {tr('/с', '/s')}
                        </span>
                      </div>
                      <Progress size={3} color={r.paused ? 'gray' : accent} value={percent} />
                      {r.error && <p role="alert">{r.error}</p>}
                    </div>
                    <button
                      title={r.paused ? tr('Продолжить', 'Resume') : tr('Пауза', 'Pause')}
                      onClick={() => void act(r.id + (r.paused ? '/resume' : '/pause'))}
                    >
                      {r.paused ? <Play /> : <Pause />}
                    </button>
                    <button title={tr('Убрать', 'Remove')} onClick={() => setRemove(r)}>
                      <X />
                    </button>
                  </article>
                )
              })}
            </div>
            {row && details?.id === row.id && (
              <Inspector
                key={row.id + String(filesView)}
                initialTab={filesView ? 1 : 0}
                download={download}
                row={row}
                info={details.info}
                close={() => select('')}
              />
            )}
            <footer>
              <span>
                {offline
                  ? tr('Нет связи', 'Disconnected')
                  : tr('Порт ', 'Port ') +
                    data.port +
                    ' · TCP' +
                    (config.running.utp ? tr(' и µTP', ' and µTP') : '') +
                    tr(' · Узлы DHT: ', ' · DHT nodes: ') +
                    (data.nodes ?? tr('выкл.', 'off'))}
              </span>
              {(search || filter !== 0) && <small>{tr('В списке', 'In view')}</small>}
              <ArrowDown />
              {bytes(shown.reduce((n, r) => n + r.down, 0))}
              {tr('/с', '/s')}
              <ArrowUp />
              {bytes(shown.reduce((n, r) => n + r.up, 0))}
              {tr('/с', '/s')}
            </footer>
          </>
        )}
      </section>
      <Modal
        opened={folder}
        onClose={() => openFolder(false)}
        title={tr('Папка загрузок', 'Download folder')}
        centered
      >
        <p>
          {config.dir}/{config.prefs.folder}
        </p>
        {rows.map((r) => (
          <button
            key={r.id}
            className="folder"
            onClick={() => {
              settings(false)
              setFilter(0)
              setSearch('')
              showFiles(true)
              select(r.id)
              openFolder(false)
            }}
          >
            <Folder />
            {r.name}
          </button>
        ))}
      </Modal>
      <Modal
        opened={adding}
        onClose={() => setAdding(false)}
        title={tr('Magnet-ссылка', 'Magnet link')}
        centered
      >
        <form
          onSubmit={(e) => {
            e.preventDefault()
            void act('magnet', uri.trim())
          }}
        >
          <TextInput
            data-autofocus
            placeholder="magnet:?xt=…"
            value={uri}
            onChange={(e) => setUri(e.currentTarget.value)}
          />
          <Button fullWidth mt="md" type="submit" disabled={!uri.trim().startsWith('magnet:?')}>
            {tr('Начать загрузку', 'Start download')}
          </Button>
        </form>
      </Modal>
      <Modal
        opened={!!remove}
        onClose={() => setRemove(null)}
        title={tr('Убрать из очереди?', 'Remove from queue?')}
        centered
      >
        <strong>{remove?.name}</strong>
        <p>{tr('Файлы останутся на сервере.', 'Files will stay on the server.')}</p>
        <Button color="red" onClick={() => remove && void act(remove.id + '/remove')}>
          {tr('Убрать', 'Remove')}
        </Button>
      </Modal>
      {playing && (
        <Player
          key={playing.tracks[playing.index].url}
          session={playing}
          close={() => play(undefined)}
        />
      )}
    </main>
  )
}
createRoot(document.getElementById('root')!).render(
  <MantineProvider
    theme={{
      defaultRadius: 'md',
      fontFamily: '-apple-system, BlinkMacSystemFont, system-ui, sans-serif',
    }}
  >
    <App />
  </MantineProvider>
)
