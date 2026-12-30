import { Button, Switch, TextInput } from '@mantine/core'
import { Settings } from 'lucide-react'
import { useState } from 'react'
import { tr } from '../../language.js'

export type Settings = {
  port: number
  download: number
  upload: number
  accent: string
  folder: string
  dht: boolean
  catalog_mib: number
  pex: boolean
  utp: boolean
  utp_fast_start: boolean
  webrtc: boolean
  auto_forward: boolean
  trackers: boolean
  web_seeds: boolean
}
export type Config = { prefs: Settings; running: Settings; dir: string; network: string[] }
export function Preferences({
  extensions,
  language,
  onLanguageChange,
  config,
  save,
  probe,
  close,
}: {
  extensions: React.JSX.Element
  language: 'ru' | 'en'
  onLanguageChange: (language: 'ru' | 'en') => void
  config: Config
  save: (p: Settings) => Promise<void>
  probe: () => Promise<string>
  close: () => void
}): React.JSX.Element {
  const switches = {
    auto_forward: tr(
      'Автопроброс через NAT-PMP или UPnP',
      'Automatic forwarding via NAT-PMP or UPnP'
    ),
    dht: tr('Поиск пиров в DHT', 'DHT peer discovery'),
    pex: tr('Обмен пирами (PEX)', 'Peer exchange (PEX)'),
    trackers: tr('Трекеры', 'Trackers'),
    webrtc: tr('WebTorrent через трекеры WS/WSS', 'WebTorrent via WS/WSS trackers'),
    utp: tr('µTP в дополнение к TCP', 'µTP alongside TCP'),
    utp_fast_start: tr('Быстрый старт µTP', 'µTP fast start'),
    web_seeds: tr('Загрузка с веб-сидов', 'Download from web seeds'),
  }
  const [p, set] = useState(config.prefs)
  const [result, report] = useState('')
  const [saving, setSaving] = useState(false)
  return (
    <form
      className="prefs"
      onSubmit={async (e) => {
        e.preventDefault()
        setSaving(true)
        try {
          await save(p)
        } finally {
          setSaving(false)
        }
      }}
    >
      <header>
        <h1>{tr('Настройки', 'Settings')}</h1>
        <button type="button" onClick={close}>
          {tr('Отмена', 'Cancel')}
        </button>
        <Button type="submit" loading={saving} size="xs" radius="xl">
          {tr('Готово', 'Done')}
        </Button>
      </header>
      <section>
        <div className="setting">
          <label htmlFor="language">{tr('Язык', 'Language')}</label>
          <select
            id="language"
            value={language}
            onChange={(event) => {
              report('')
              onLanguageChange(event.target.value === 'ru' ? 'ru' : 'en')
            }}
          >
            <option lang="ru" value="ru">
              Русский
            </option>
            <option lang="en" value="en">
              English
            </option>
          </select>
        </div>
        <div className="setting">
          {tr('Акцентный цвет', 'Accent color')}
          <div className="colors">
            {['#0876e2', '#6454d6', '#a53cc2', '#d73171', '#cc5322', '#138153', '#526071'].map(
              (c) => (
                <button
                  type="button"
                  key={c}
                  title={c}
                  style={{ background: c }}
                  className={p.accent === c ? 'chosen' : ''}
                  onClick={() => set({ ...p, accent: c })}
                />
              )
            )}
          </div>
        </div>
        {extensions}
        <h2>{tr('Новые загрузки', 'New downloads')}</h2>
        <label>
          {config.dir}/
          <TextInput
            size="xs"
            placeholder={tr('Подпапка', 'Subfolder')}
            value={p.folder}
            onChange={(e) => set({ ...p, folder: e.target.value })}
          />
        </label>
        <p>
          {tr(
            'Уже добавленные торренты останутся в своих папках.',
            'Existing torrents will stay in their current folders.'
          )}
        </p>
        <h2>{tr('Ограничения скорости', 'Speed limits')}</h2>
        {(['download', 'upload'] as const).map((k) => (
          <label key={k}>
            {k === 'download' ? tr('Загрузка', 'Download') : tr('Отдача', 'Upload')}
            <select value={p[k]} onChange={(e) => set({ ...p, [k]: Number(e.target.value) })}>
              {[0, 16, 32, 64, 128, 256, 512, 1024, 2048, 5120, 10240, 20480, 51200, 102400].map(
                (v) => (
                  <option key={v} value={v}>
                    {v >= 1024
                      ? v / 1024 + tr(' МиБ/с', ' MiB/s')
                      : v
                        ? v + tr(' КиБ/с', ' KiB/s')
                        : tr('Без лимита', 'Unlimited')}
                  </option>
                )
              )}
            </select>
          </label>
        ))}
        <h2>{tr('Сеть', 'Network')}</h2>
        <p>
          {tr(
            'Сетевые параметры применятся после перезапуска сервера. При смене порта обновите оба проброса в Compose.',
            'Network settings take effect after the server restarts. If you change the port, update both port mappings in Compose.'
          )}
        </p>
        <label>
          {tr('Входящий порт', 'Listening port')}
          <input
            required
            type="number"
            min="1024"
            max="65535"
            value={p.port || ''}
            onChange={(e) => set({ ...p, port: Number(e.target.value) })}
          />
        </label>
        <div className="setting">
          {tr('Сейчас · порт', 'Current port ·')} {config.running.port}
          <Button
            type="button"
            size="xs"
            variant="light"
            onClick={async () => {
              report(tr('Проверяем…', 'Testing…'))
              try {
                report(await probe())
              } catch (e) {
                report(String(e))
              }
            }}
          >
            {tr('Проверить TCP извне', 'Test external TCP')}
          </Button>
        </div>
        <p>
          {tr(
            'ipify определит внешний IPv4, Transmission проверит доступность порта.',
            'ipify detects your external IPv4 address and Transmission checks port availability.'
          )}
        </p>
        {result && <p>{result}</p>}
        <p>TCP · {config.network[0]}</p>
        <p>UDP · {config.running.utp ? config.network[1] : tr('µTP выключен', 'µTP disabled')}</p>
        <div className="setting">
          <label htmlFor="catalog">{tr('Локальный каталог DHT', 'Local DHT catalog')}</label>
          <select
            id="catalog"
            value={p.catalog_mib}
            onChange={(e) => set({ ...p, catalog_mib: Number(e.target.value) })}
          >
            <option value="0">{tr('Выкл.', 'Off')}</option>
            {[4, 16, 64].map((n) => (
              <option key={n} value={n}>
                {n} {tr('МиБ', 'MiB')}
              </option>
            ))}
          </select>
        </div>
        <small>
          {tr(
            'При включённом DHT клиент запрашивает метаданные у пиров в фоне. Поиск по каталогу локальный.',
            'With DHT enabled, the client requests metadata from peers in the background. Catalog searches stay local.'
          )}
        </small>
        {(Object.keys(switches) as (keyof typeof switches)[]).map((k) => (
          <div key={k} className="setting">
            {switches[k]}
            <Switch
              aria-label={switches[k]}
              disabled={k === 'utp_fast_start' && !p.utp}
              checked={p[k]}
              onChange={() => set({ ...p, [k]: !p[k] })}
            />
          </div>
        ))}
        <h2>{tr('О приложении', 'About')}</h2>
        <p>
          {tr(
            'Z-Torrent Server · Rust · Обновляется через Docker Compose',
            'Z-Torrent Server · Rust · Update via Docker Compose'
          )}
        </p>
      </section>
    </form>
  )
}
