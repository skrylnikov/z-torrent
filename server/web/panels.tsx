import { Button, Switch, TextInput } from '@mantine/core'
import { Download, X } from 'lucide-react'
import { useState } from 'react'

import { tr } from './language.js'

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
export type Settings = {
  port: number
  download: number
  upload: number
  accent: string
  folder: string
  dht: boolean
  pex: boolean
  utp: boolean
  auto_forward: boolean
  trackers: boolean
  web_seeds: boolean
}
export type Config = { prefs: Settings; running: Settings; dir: string; network: string[] }
export function bytes(n: number): string {
  if (!n) return tr('0 Б', '0 B')
  const i = Math.min(4, Math.floor(Math.log(n) / Math.log(1024)))
  return (
    (n / 1024 ** i).toFixed(1) +
    ' ' +
    [tr('Б', 'B'), tr('КиБ', 'KiB'), tr('МиБ', 'MiB'), tr('ГиБ', 'GiB'), tr('ТиБ', 'TiB')][i]
  )
}
export function status(r: Row): string {
  if (r.error) return tr('Ошибка', 'Error')
  if (r.queued) return tr('В очереди', 'Queued')
  if (r.paused) return tr('На паузе', 'Paused')
  if (r.finished) {
    if (r.up) return tr('Раздаётся', 'Seeding')
    if (!r.peers)
      return r.known ? tr('Нет подключений', 'No connections') : tr('Поиск пиров', 'Finding peers')
    return r.peers === r.seeds
      ? tr('Только сиды', 'Seeds only')
      : tr('Ожидание запросов', 'Awaiting requests')
  }
  if (r.down) return tr('Загрузка', 'Downloading')
  return r.peers
    ? tr('Ожидание данных', 'Waiting for data')
    : r.known
      ? tr('Подключение', 'Connecting')
      : tr('Поиск пиров', 'Finding peers')
}
export function Inspector({
  row: r,
  info: d,
  download,
  initialTab,
  close,
}: {
  row: Row
  info: Info
  initialTab: number
  download: (index: number, name: string) => void
  close: () => void
}): React.JSX.Element {
  const [tab, setTab] = useState(initialTab)
  const tabs = [
    tr('Обзор', 'Overview'),
    tr('Файлы · ', 'Files · ') + d.files.length,
    tr('Трекеры · ', 'Trackers · ') + d.trackers.length,
    tr('Соединения · ', 'Connections · ') + d.connections.length,
    tr('Раздача', 'Seeding'),
  ]
  const overview = [
    [
      tr('Версия', 'Version'),
      'BitTorrent ' +
        ({ V1: 'v1', V2: 'v2', Hybrid: tr('v1 + v2 (гибрид)', 'v1 + v2 (hybrid)') }[d.version] ??
          d.version),
    ],
    [tr('Папка', 'Folder'), d.folder],
    [tr('Готово', 'Completed'), bytes(r.done) + tr(' из ', ' of ') + bytes(r.size)],
    [
      tr('Трафик', 'Traffic'),
      '↓ ' +
        bytes(r.lifetime[0]) +
        '   ↑ ' +
        bytes(r.lifetime[1]) +
        tr('   ·   Рейтинг ', '   ·   Ratio ') +
        ratio(r.lifetime),
    ],
    [
      tr('Части', 'Pieces'),
      d.pieces +
        ' × ' +
        bytes(d.piece) +
        ' · ' +
        (d.private ? tr('Приватный', 'Private') : tr('Публичный', 'Public')),
    ],
    ['Info hash', r.id],
  ]
  return (
    <section className="inspect">
      <div className="line">
        <strong>{r.name}</strong>
        <button title={tr('Закрыть подробности', 'Close details')} onClick={close}>
          <X />
        </button>
      </div>
      <nav>
        {tabs.map((t, i) => (
          <button key={i} className={tab === i ? 'active' : ''} onClick={() => setTab(i)}>
            {t}
          </button>
        ))}
      </nav>
      <div className="facts">
        {(tab === 0 || tab === 4) &&
          (tab === 0 ? overview : d.facts).map(([k, v]) => (
            <div key={k}>
              <span>{k}</span>
              {v}
            </div>
          ))}
        {tab === 1 &&
          d.files.map(([name, total, done], i) => (
            <div key={i}>
              <strong title={name}>{name}</strong>
              {bytes(done)} {tr('из', 'of')} {bytes(total)} ·{' '}
              {total ? Math.floor((done * 100) / total) : 100}%
              {done === total && (
                <button
                  title={tr('Скачать файл', 'Download file')}
                  onClick={() => download(i, name)}
                >
                  <Download />
                </button>
              )}
            </div>
          ))}
        {tab === 2 &&
          (d.trackers.length
            ? d.trackers.map(([host, state], i) => (
                <div key={i}>
                  <strong>{host}</strong>
                  {state}
                </div>
              ))
            : tr('В метаданных нет трекеров', 'No trackers in metadata'))}
        {tab === 3 &&
          (d.connections.length ? (
            <table>
              <thead>
                <tr>
                  {[
                    tr('Адрес', 'Address'),
                    tr('Направление', 'Direction'),
                    tr('Протокол', 'Protocol'),
                    tr('Прогресс', 'Progress'),
                    tr('↓ Получено', '↓ Downloaded'),
                    tr('↑ Отдано', '↑ Uploaded'),
                  ].map((k) => (
                    <th key={k}>{k}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {d.connections.map(([host, incoming, protocol, pieces, down, up, mse], i) => (
                  <tr key={i}>
                    <td>{host}</td>
                    <td>{incoming ? tr('Входящее', 'Incoming') : tr('Исходящее', 'Outgoing')}</td>
                    <td>
                      {protocol}
                      {mse ? ' · MSE' : ''}
                    </td>
                    <td>
                      {pieces === d.pieces
                        ? tr('Сид', 'Seed')
                        : Math.floor((100 * pieces) / d.pieces) + '%'}
                    </td>
                    <td>{bytes(down)}</td>
                    <td>{bytes(up)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : r.paused ? (
            tr('Торрент на паузе', 'Torrent paused')
          ) : (
            tr('Нет активных соединений', 'No active connections')
          ))}
      </div>
    </section>
  )
}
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
    trackers: tr('Трекеры HTTP, HTTPS и UDP', 'HTTP, HTTPS and UDP trackers'),
    utp: tr('µTP в дополнение к TCP', 'µTP alongside TCP'),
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
        {(Object.keys(switches) as (keyof typeof switches)[]).map((k) => (
          <div key={k} className="setting">
            {switches[k]}
            <Switch
              aria-label={switches[k]}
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

type Traffic = [number, number]

function ratio([down, up]: Traffic): string {
  return down ? (up / down).toFixed(2) : up ? '∞' : '—'
}

export function Statistics({ totals, samples }: { totals: Traffic; samples: Traffic[] }) {
  return (
    <div className="traffic">
      <h1>{tr('Статистика', 'Statistics')}</h1>
      <div className="metrics">
        {[tr('Скачано', 'Downloaded'), tr('Отдано', 'Uploaded'), tr('Рейтинг', 'Ratio')].map(
          (name, i) => (
            <div key={name}>
              {name}
              <strong>{i === 2 ? ratio(totals) : bytes(totals[i])}</strong>
            </div>
          )
        )}
      </div>
      <small>
        {tr(
          'За всё время · Рейтинг равен отношению отданного к скачанному',
          'All time · Ratio is uploaded data divided by downloaded data'
        )}
      </small>
      {[tr('↓ Загрузка', '↓ Download'), tr('↑ Раздача', '↑ Upload')].map((label, i) => {
        const values = samples.map((pair) => pair[i])
        const peak = Math.max(0, ...values)
        return (
          <section key={label} style={{ color: i ? '#108469' : 'var(--accent)' }}>
            <b>{label}</b>
            <strong>
              {bytes(values.at(-1) ?? 0)}
              {tr('/с', '/s')}
            </strong>
            <div className="histogram">
              {values.map((v, j) => (
                <div
                  key={j}
                  title={
                    bytes(v) +
                    tr('/с · ', '/s · ') +
                    (values.length - j - 1) +
                    tr(' с назад', ' s ago')
                  }
                  style={{ height: (100 * v) / (peak || 1) + '%' }}
                />
              ))}
            </div>
            <div className="axis">
              <span>{tr('60 с назад', '60 s ago')}</span>
              {tr('Пик', 'Peak')} {bytes(peak)}
              {tr('/с', '/s')}
              <span>{tr('Сейчас', 'Now')}</span>
            </div>
          </section>
        )
      })}
    </div>
  )
}
