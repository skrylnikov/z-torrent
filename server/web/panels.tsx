import { Button, Switch, TextInput } from '@mantine/core'
import { Download, X } from 'lucide-react'
import { useState } from 'react'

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
  if (!n) return '0 Б'
  const i = Math.min(4, Math.floor(Math.log(n) / Math.log(1024)))
  return (n / 1024 ** i).toFixed(1) + ' ' + ['Б', 'КиБ', 'МиБ', 'ГиБ', 'ТиБ'][i]
}
export function status(r: Row): string {
  if (r.error) return 'Ошибка'
  if (r.paused) return 'На паузе'
  if (r.finished) {
    if (r.up) return 'Раздаётся'
    if (!r.peers) return r.known ? 'Нет подключений' : 'Поиск пиров'
    return r.peers === r.seeds ? 'Только сиды' : 'Ожидание запросов'
  }
  if (r.down) return 'Загрузка'
  return r.peers ? 'Ожидание данных' : r.known ? 'Подключение' : 'Поиск пиров'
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
    'Обзор',
    'Файлы · ' + d.files.length,
    'Трекеры · ' + d.trackers.length,
    'Соединения · ' + d.connections.length,
    'Раздача',
  ]
  const overview = [
    [
      'Версия',
      'BitTorrent ' + ({ V1: 'v1', V2: 'v2', Hybrid: 'v1 + v2 (гибрид)' }[d.version] ?? d.version),
    ],
    ['Папка', d.folder],
    ['Готово', bytes(r.done) + ' из ' + bytes(r.size)],
    [
      'Трафик',
      '↓ ' +
        bytes(r.lifetime[0]) +
        '   ↑ ' +
        bytes(r.lifetime[1]) +
        '   ·   Рейтинг ' +
        ratio(r.lifetime),
    ],
    ['Части', d.pieces + ' × ' + bytes(d.piece) + ' · ' + (d.private ? 'Приватный' : 'Публичный')],
    ['Info hash', r.id],
  ]
  return (
    <section className="inspect">
      <div className="line">
        <strong>{r.name}</strong>
        <button title="Закрыть подробности" onClick={close}>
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
              {bytes(done)} из {bytes(total)} · {total ? Math.floor((done * 100) / total) : 100}%
              {done === total && (
                <button title="Скачать файл" onClick={() => download(i, name)}>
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
            : 'В метаданных нет трекеров')}
        {tab === 3 &&
          (d.connections.length ? (
            <table>
              <thead>
                <tr>
                  {['Адрес', 'Направление', 'Протокол', 'Прогресс', '↓ Получено', '↑ Отдано'].map(
                    (k) => (
                      <th key={k}>{k}</th>
                    )
                  )}
                </tr>
              </thead>
              <tbody>
                {d.connections.map(([host, incoming, protocol, pieces, down, up, mse], i) => (
                  <tr key={i}>
                    <td>{host}</td>
                    <td>{incoming ? 'Входящее' : 'Исходящее'}</td>
                    <td>
                      {protocol}
                      {mse ? ' · MSE' : ''}
                    </td>
                    <td>
                      {pieces === d.pieces ? 'Сид' : Math.floor((100 * pieces) / d.pieces) + '%'}
                    </td>
                    <td>{bytes(down)}</td>
                    <td>{bytes(up)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : r.paused ? (
            'Торрент на паузе'
          ) : (
            'Нет активных соединений'
          ))}
      </div>
    </section>
  )
}
const switches = {
  auto_forward: 'Автопроброс через NAT-PMP или UPnP',
  dht: 'Поиск пиров в DHT',
  pex: 'Обмен пирами (PEX)',
  trackers: 'Трекеры HTTP, HTTPS и UDP',
  utp: 'µTP в дополнение к TCP',
  web_seeds: 'Загрузка с веб-сидов',
}
export function Preferences({
  config,
  save,
  probe,
  close,
}: {
  config: Config
  save: (p: Settings) => Promise<void>
  probe: () => Promise<string>
  close: () => void
}): React.JSX.Element {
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
        <h1>Настройки</h1>
        <button type="button" onClick={close}>
          Отмена
        </button>
        <Button type="submit" loading={saving} size="xs" radius="xl">
          Готово
        </Button>
      </header>
      <section>
        <div className="setting">
          Акцентный цвет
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
        <h2>Новые загрузки</h2>
        <label>
          {config.dir}/
          <TextInput
            size="xs"
            placeholder="Подпапка"
            value={p.folder}
            onChange={(e) => set({ ...p, folder: e.target.value })}
          />
        </label>
        <p>Уже добавленные торренты останутся в своих папках.</p>
        <h2>Ограничения скорости</h2>
        {(['download', 'upload'] as const).map((k) => (
          <label key={k}>
            {k === 'download' ? 'Загрузка' : 'Отдача'}
            <select value={p[k]} onChange={(e) => set({ ...p, [k]: Number(e.target.value) })}>
              {[0, 16, 32, 64, 128, 256, 512, 1024, 2048, 5120, 10240, 20480, 51200, 102400].map(
                (v) => (
                  <option key={v} value={v}>
                    {v >= 1024 ? v / 1024 + ' МиБ/с' : v ? v + ' КиБ/с' : 'Без лимита'}
                  </option>
                )
              )}
            </select>
          </label>
        ))}
        <h2>Сеть</h2>
        <p>
          Сетевые параметры применятся после перезапуска сервера. При смене порта обновите оба
          проброса в Compose.
        </p>
        <label>
          Входящий порт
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
          Сейчас · порт {config.running.port}
          <Button
            type="button"
            size="xs"
            variant="light"
            onClick={async () => {
              report('Проверяем…')
              try {
                report(await probe())
              } catch (e) {
                report(String(e))
              }
            }}
          >
            Проверить TCP извне
          </Button>
        </div>
        <p>ipify определит внешний IPv4, Transmission проверит доступность порта.</p>
        {result && <p>{result}</p>}
        <p>TCP · {config.network[0]}</p>
        <p>UDP · {config.running.utp ? config.network[1] : 'µTP выключен'}</p>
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
        <h2>О приложении</h2>
        <p>Z-Torrent Server · Rust · Обновляется через Docker Compose</p>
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
      <h1>Статистика</h1>
      <div className="metrics">
        {['Скачано', 'Отдано', 'Рейтинг'].map((name, i) => (
          <div key={name}>
            {name}
            <strong>{i === 2 ? ratio(totals) : bytes(totals[i])}</strong>
          </div>
        ))}
      </div>
      <small>За всё время · Рейтинг равен отношению отданного к скачанному</small>
      {['↓ Загрузка', '↑ Раздача'].map((label, i) => {
        const values = samples.map((pair) => pair[i])
        const peak = Math.max(0, ...values)
        return (
          <section key={label} style={{ color: i ? '#108469' : 'var(--accent)' }}>
            <b>{label}</b>
            <strong>{bytes(values.at(-1) ?? 0)}/с</strong>
            <div className="histogram">
              {values.map((v, j) => (
                <div
                  key={j}
                  title={bytes(v) + '/с · ' + (values.length - j - 1) + ' с назад'}
                  style={{ height: (100 * v) / (peak || 1) + '%' }}
                />
              ))}
            </div>
            <div className="axis">
              <span>60 с назад</span>Пик {bytes(peak)}/с<span>Сейчас</span>
            </div>
          </section>
        )
      })}
    </div>
  )
}
