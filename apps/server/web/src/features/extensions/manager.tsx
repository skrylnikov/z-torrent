import { Button, FileButton, Loader } from '@mantine/core'
import { Copy, Settings, Trash2, Upload } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { tr } from '../../language.js'

import type { ApiRequest } from '../../api.js'
import type { Track, PanelView, Playback, Package, State, ExtensionReply } from './types.js'
import { Cleaner, Options } from './options.js'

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

export function Extensions({
  request,
  play,
  stop,
}: {
  request: ApiRequest
  play: (next: Playback) => void
  stop: (id: string) => void
}): React.JSX.Element {
  const [state, set] = useState<State>()
  const catalog = state?.catalog ?? []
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
        const data = (await response.json()) as State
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
    setPending(id ?? action)
    revision.current++
    report('')
    reveal('')
    try {
      const response = await request(
        file ? 'extensions/package' : 'extensions',
        file || JSON.stringify({ action, id, ...options })
      )
      const data = (await response.json()) as ExtensionReply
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
                  loading={slow && !!pending?.endsWith('_runtime')}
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
                  : item
                    ? tr(item.ru, item.en)
                    : undefined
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
                          : item && void act('install', item.id)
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
                                      <span>{panel.view.rows[track.row]?.label ?? track.url}</span>
                                      <small>{panel.view.rows[track.row]?.value}</small>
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
