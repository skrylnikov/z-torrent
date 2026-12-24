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

import { bytes, Statistics, Inspector, Preferences, status } from './panels.js'
import type { Row, Info, Config, Settings as Prefs } from './panels.js'
import './style.css'

const queue = atom<{
  statistics: [[number, number], [number, number][]]
  rows: Row[]
  nodes: number | null
  port: number
} | null>(null)
const filters = ['Все торренты', 'Загрузки', 'Раздачи', 'На паузе', 'Статистика']
const icons = [Inbox, ArrowDown, ArrowUp, Pause, ChartNoAxesCombined]
function category(r: Row): number {
  return r.paused ? 3 : r.finished ? 2 : 1
}

function App(): React.JSX.Element {
  const data = useStore(queue)
  const [password, setPassword] = useState('')
  const [key, setKey] = useState('')
  const [error, setError] = useState('')
  const [offline, setOffline] = useState(false)
  const [magnets, setMagnets] = useState(0)
  const [pending, setPending] = useState(0)
  const [filter, setFilter] = useState(0)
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
  function logout(): void {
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
        Authorization: 'Bearer ' + key,
        ...(path === 'settings' && body ? { 'Content-Type': 'application/json' } : {}),
      },
      body,
      signal,
    })
    if (res.status === 401) {
      logout()
      throw Error('Неверный пароль')
    }
    if (!res.ok) throw Error((await res.text()) || 'Ошибка сервера')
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
  }, [key, revision, selected, offline])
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
        filter === 4 ||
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
            label="Пароль сервера"
            value={password}
            onChange={(e) => setPassword(e.currentTarget.value)}
            error={error}
          />
          <Button mt="lg" radius="xl" fullWidth type="submit" loading={!!key}>
            Войти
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
      placeholder="Поиск"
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
              title={i === 4 ? name : name + ' · ' + count}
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
                  {i !== 4 && <span>{count}</span>}
                </>
              )}
            </button>
          )
        })}
        <div className="space" />
        <button
          className={prefs ? 'active' : ''}
          title="Настройки"
          onClick={() => {
            settings(true)
            if (innerWidth < 650) collapse(true)
            void configLoad().catch((e) => setError(String(e)))
          }}
        >
          <Settings />
          {!compact && 'Настройки'}
        </button>
        <button title="Папка загрузок" onClick={() => openFolder(true)}>
          <Folder />
          {!compact && 'Папка загрузок'}
        </button>
        <button title="Выйти" disabled={pending > 0} onClick={logout}>
          <LogOut />
          {!compact && 'Выйти'}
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
            config={config}
            save={save}
            close={() => settings(false)}
            probe={async () => (await (await request('probe', '')).json()).join(' · ')}
          />
        ) : filter === 4 ? (
          <Statistics totals={data.statistics[0]} samples={data.statistics[1]} />
        ) : (
          <>
            <header>
              <button
                title={compact ? 'Развернуть меню' : 'Свернуть меню'}
                onClick={() => collapse(!compact)}
              >
                {compact ? <PanelLeftOpen /> : <PanelLeftClose />}
              </button>
              <h1>{filters[filter]}</h1>
              {compact && searchBox}
              <button title="Magnet из буфера" onClick={() => void paste()}>
                <Copy />
                {!compact && <span>Magnet из буфера</span>}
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
                    title="Добавить"
                    leftSection={<Plus />}
                    {...props}
                  >
                    Добавить
                  </Button>
                )}
              </FileButton>
            </header>
            {magnets > 0 && <p>Получение метаданных… {magnets}</p>}
            {changed && <p>Сетевые настройки изменятся после перезапуска сервера.</p>}
            <div className="queue">
              {!shown.length && (
                <div className="empty">
                  <Inbox size={42} />
                  <h2>{rows.length ? 'Ничего не найдено' : 'Нет загрузок'}</h2>
                  {rows.length
                    ? 'Измените запрос или выберите другую категорию.'
                    : 'Выберите .torrent или добавьте magnet-ссылку из буфера.'}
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
                          {!r.finished && percent.toFixed(1) + '% · ' + bytes(r.done) + ' из '}
                          {bytes(r.size)}
                        </strong>
                        {!r.paused && (
                          <span>
                            Пиры {r.peers} · Сиды {r.seeds}
                          </span>
                        )}
                        <span>↓ {bytes(r.down)}/с</span>
                        <span>↑ {bytes(r.up)}/с</span>
                      </div>
                      <Progress size={3} color={r.paused ? 'gray' : accent} value={percent} />
                      {r.error && <p role="alert">{r.error}</p>}
                    </div>
                    <button
                      title={r.paused ? 'Продолжить' : 'Пауза'}
                      onClick={() => void act(r.id + (r.paused ? '/resume' : '/pause'))}
                    >
                      {r.paused ? <Play /> : <Pause />}
                    </button>
                    <button title="Убрать" onClick={() => setRemove(r)}>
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
                  ? 'Нет связи'
                  : 'Порт ' +
                    data.port +
                    ' · TCP' +
                    (config.running.utp ? ' и µTP' : '') +
                    ' · Узлы DHT: ' +
                    (data.nodes ?? 'выкл.')}
              </span>
              {(search || filter !== 0) && <small>В списке</small>}
              <ArrowDown />
              {bytes(shown.reduce((n, r) => n + r.down, 0))}/с
              <ArrowUp />
              {bytes(shown.reduce((n, r) => n + r.up, 0))}/с
            </footer>
          </>
        )}
      </section>
      <Modal opened={folder} onClose={() => openFolder(false)} title="Папка загрузок" centered>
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
      <Modal opened={adding} onClose={() => setAdding(false)} title="Magnet-ссылка" centered>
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
            Начать загрузку
          </Button>
        </form>
      </Modal>
      <Modal opened={!!remove} onClose={() => setRemove(null)} title="Убрать из очереди?" centered>
        <strong>{remove?.name}</strong>
        <p>Файлы останутся на сервере.</p>
        <Button color="red" onClick={() => remove && void act(remove.id + '/remove')}>
          Убрать
        </Button>
      </Modal>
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
