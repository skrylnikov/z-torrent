import { Button, FileButton, Modal, PasswordInput, TextInput } from '@mantine/core'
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
  Plus,
  Search,
  Settings,
  X,
} from 'lucide-react'
import { atom } from 'nanostores'
import { useState, useEffect } from 'react'

import { Extensions } from './features/extensions/manager.js'
import { SectionView } from './features/extensions/section.js'
import { sectionIcons, slotKey, slotTitle, type Slot } from './features/extensions/sidebar.js'
import { Player } from './features/extensions/player.js'
import type { Playback } from './features/extensions/types.js'
import { Inspector } from './features/torrents/inspector.js'
import { Publisher } from './features/torrents/publisher.js'
import { createRequest } from './api.js'
import { download } from './features/torrents/download.js'
import { TorrentRow } from './features/torrents/row.js'
import type { Row, Info } from './features/torrents/types.js'
import {
  Preferences,
  type Config,
  type Settings as Prefs,
} from './features/settings/preferences.js'
import { Statistics } from './features/statistics/statistics.js'
import { bytes } from './bytes.js'
import { changeLanguage, language, tr } from './language.js'

type Queue = {
  subscriptions: {
    id: string
    name: string
    seq: string
    hash: string
    busy: boolean
    pending: boolean
    items?: [string, string][] | null
    publisher?: string | null
    automatic: boolean
    error: string | null
  }[]
  sidebar: Slot[] | null
  statistics: [[number, number], [number, number][]]
  rows: Row[]
  nodes: number | null
  port: number
}
const queue = atom<Queue | null>(null)
const icons = [Inbox, ArrowDown, ArrowUp, Pause, ChartNoAxesCombined, Search]
function category(r: Row): number {
  return r.paused ? 3 : r.finished ? 2 : 1
}

export function App(): React.JSX.Element {
  const [slots, setSlots] = useState<Slot[]>([])
  const filters = [
    tr('Все торренты', 'All torrents'),
    tr('Загрузки', 'Downloads'),
    tr('Раздачи', 'Seeding'),
    tr('На паузе', 'Paused'),
    tr('Статистика', 'Statistics'),
    tr('Поиск DHT', 'DHT search'),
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
  const request = createRequest(key, logout)
  const browsing = filter === 5
  const [catalog, setCatalog] = useState<{
    total: number
    bytes: number
    limit: number
    last_hour: number
    entries: {
      hash: string
      name: string
      size: number
      files: number
      seeds: number | null
      peers: number | null
    }[]
  }>()
  useEffect(() => {
    setCatalog(undefined)
    if (
      !key ||
      (!browsing && filter !== 0) ||
      !config?.running.catalog_mib ||
      (!browsing && !search.trim()) ||
      new TextEncoder().encode(search).length > 1024
    )
      return
    const controller = new AbortController()
    const { signal } = controller
    let timer: number
    function loadCatalog(): void {
      void request('catalog/view', search, signal)
        .then(async (response) => {
          const entries = (await response.json()) as typeof catalog
          if (!signal.aborted) {
            setCatalog(entries)
            if (browsing) timer = window.setTimeout(loadCatalog, 30000)
          }
        })
        .catch((e) => {
          if (!signal.aborted) setError(String(e))
        })
    }
    timer = window.setTimeout(loadCatalog, 250)
    return () => {
      clearTimeout(timer)
      controller.abort()
    }
  }, [key, search, filter, browsing, config?.running.catalog_mib])
  async function configLoad(): Promise<void> {
    const settings = (await (await request('settings')).json()) as Config
    configure(settings)
  }
  useEffect(() => {
    if (!key) return
    const controller = new AbortController()
    const { signal } = controller
    let timer: number
    async function poll(): Promise<void> {
      try {
        const value = (await (await request('torrents', undefined, signal)).json()) as Queue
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
          const info = (await (
            await request('torrents/' + selected, undefined, signal)
          ).json()) as Info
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
    } catch {
      setAdding(true)
      return
    }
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
    [
      'port',
      'dht',
      'catalog_mib',
      'utp',
      'utp_fast_start',
      'webrtc',
      'web_seeds',
      'pex',
      'trackers',
      'auto_forward',
    ] as const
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
          const Icon = icons[i] ?? Inbox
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
            probe={async (): Promise<string> => {
              const results: unknown = await (await request('probe', '')).json()
              if (
                !Array.isArray(results) ||
                !results.every((item: unknown) => typeof item === 'string')
              )
                throw new Error('Invalid probe response')
              return results.join(' · ')
            }}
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
              <button
                title={tr('Подписаться на RSS', 'Subscribe to RSS')}
                onClick={() => {
                  setUri('')
                  setAdding(true)
                }}
              >
                RSS
              </button>
              <Publisher />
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
              {browsing && (
                <section className="subscription" aria-live="polite">
                  {!config.running.catalog_mib ? (
                    tr(
                      'Включите каталог DHT в настройках и перезапустите сервер.',
                      'Enable the DHT catalog in settings and restart the server.'
                    )
                  ) : new TextEncoder().encode(search).length > 1024 ? (
                    tr('Слишком длинный запрос', 'Search query too long')
                  ) : catalog ? (
                    <>
                      <strong>
                        {tr('В каталоге', 'Indexed')} {catalog.total}
                      </strong>
                      <span>
                        {tr('За последний час', 'Last hour')} +{catalog.last_hour}
                      </span>
                      <span>
                        {bytes(catalog.bytes)} / {bytes(catalog.limit)}
                      </span>
                      <span>
                        {tr('Показано', 'Shown')} {catalog.entries.length} / 50
                      </span>
                      <Button
                        size="compact-xs"
                        variant="subtle"
                        disabled={!catalog.entries.length}
                        onClick={() =>
                          void download(
                            () => request('catalog.rss', search),
                            setError,
                            'catalog.rss'
                          )
                        }
                      >
                        {tr('Сохранить RSS', 'Save RSS')}
                      </Button>
                      {!config.running.dht && <span>{tr('DHT выключен', 'DHT disabled')}</span>}
                    </>
                  ) : (
                    tr('Поиск…', 'Searching…')
                  )}
                </section>
              )}
              {!browsing &&
                data?.subscriptions?.map((s) => (
                  <section key={s.id} className="subscription">
                    <strong title={s.id}>
                      {s.items
                        ? s.name
                        : tr('Подписка', 'Subscription') + ' · ' + s.name + ' · v' + s.seq}
                    </strong>
                    <code title={s.hash}>{s.hash.slice(0, 12)}</code>
                    {s.publisher && (
                      <span>
                        {tr(
                          'Сверьте отпечаток издателя перед автозагрузкой',
                          'Check the publisher fingerprint before enabling auto-download'
                        )}{' '}
                        · SHA-256 <code>{s.publisher}</code>
                      </span>
                    )}
                    {[
                      ...(s.items && s.hash && s.pending
                        ? []
                        : [['check', tr('Проверить', 'Check')]]),
                      ...(s.items
                        ? s.items.map(([token, title]) => [
                            'take-' + token,
                            tr('Скачать', 'Download') + ' · ' + title,
                          ])
                        : s.pending
                          ? [['download', tr('Скачать', 'Download')]]
                          : []),
                      ...(!s.items || s.publisher
                        ? [
                            s.automatic
                              ? ['manual', tr('Отключить автозагрузку', 'Disable auto-download')]
                              : ['auto', tr('Включить автозагрузку', 'Enable auto-download')],
                          ]
                        : []),
                      ['unsubscribe', tr('Отписаться', 'Unsubscribe')],
                    ].map(([action, label]) => (
                      <Button
                        key={action}
                        size="compact-xs"
                        variant="subtle"
                        disabled={s.busy}
                        onClick={() =>
                          void request('subscriptions/' + s.id + '/' + action, '')
                            .then(() => refresh((n) => n + 1))
                            .catch((e) => setError(String(e)))
                        }
                      >
                        {label}
                      </Button>
                    ))}
                    {s.error && <span role="alert">{s.error}</span>}
                  </section>
                ))}
              {catalog?.entries.slice(0, browsing ? 50 : 10).map((item) => (
                <section key={item.hash} className="subscription">
                  <strong title={item.hash}>DHT · {item.name}</strong>
                  <span>
                    {bytes(item.size)} · {tr('Файлов', 'Files')} {item.files}
                    {browsing &&
                      (item.seeds == null
                        ? tr(' · Нет данных о пирах', ' · Peers unknown')
                        : ` · ${tr('Сиды', 'Seeds')} ≈${item.seeds} · ${tr('Пиры', 'Peers')} ≈${item.peers}`)}
                  </span>
                  <Button
                    size="compact-xs"
                    onClick={() => void act('magnet', 'magnet:?xt=urn:btih:' + item.hash)}
                  >
                    {tr('Добавить', 'Add')}
                  </Button>
                </section>
              ))}
              {browsing && catalog && !catalog.entries.length && (
                <div className="empty">
                  <Search size={42} />
                  <h2>
                    {catalog.total
                      ? tr('Ничего не найдено', 'No matches')
                      : tr('Каталог пока пуст', 'Catalog is empty')}
                  </h2>
                </div>
              )}
              {!browsing && !shown.length && !catalog?.entries.length && (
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
              {shown.map((r) => (
                <TorrentRow
                  key={r.id}
                  row={r}
                  active={selected === r.id}
                  accent={accent}
                  showFiles={showFiles}
                  select={select}
                  act={act}
                  setRemove={setRemove}
                />
              ))}
            </div>
            {row && details?.id === row.id && (
              <Inspector
                key={row.id + String(filesView)}
                initialTab={filesView ? 1 : 0}
                follow={() => void act(row.id + '/follow')}
                addFeedItem={(index) => void act(row.id + '/feed/' + index)}
                download={(index, path) =>
                  download(
                    () => request('torrents/' + selected + '/files/' + index),
                    setError,
                    path
                  )
                }
                row={row}
                info={details.info}
                close={() => select('')}
              />
            )}
            {!browsing && (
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
            )}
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
        title={tr('Magnet-ссылка или RSS', 'Magnet link or RSS')}
        centered
      >
        <form
          onSubmit={(e) => {
            e.preventDefault()
            void act(uri.trim().startsWith('magnet:?') ? 'magnet' : 'rss', uri.trim())
          }}
        >
          <TextInput
            data-autofocus
            placeholder="magnet:?xt=… / https://…/feed.rss"
            value={uri}
            onChange={(e) => setUri(e.currentTarget.value)}
          />
          <Button
            fullWidth
            mt="md"
            type="submit"
            disabled={!/^(magnet:\?|https?:\/\/)/.test(uri.trim())}
          >
            {uri.trim().startsWith('http')
              ? tr('Подписаться на RSS', 'Subscribe to RSS')
              : tr('Начать загрузку', 'Start download')}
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
          key={playing.tracks[playing.index]?.url}
          session={playing}
          request={request}
          close={() => play(undefined)}
        />
      )}
    </main>
  )
}
