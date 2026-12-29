import { Download, X } from 'lucide-react'
import { useState } from 'react'
import { tr } from '../../language.js'

import { bytes } from '../../bytes.js'
import type { Row, Info } from './types.js'
import { ratio } from '../../traffic.js'

export function Inspector({
  row: r,
  info: d,
  follow,
  addFeedItem,
  download,
  initialTab,
  close,
}: {
  row: Row
  info: Info
  initialTab: number
  follow: () => void
  addFeedItem: (index: number) => void
  download: (index: number, name: string) => void
  close: () => void
}): React.JSX.Element {
  const [tab, setTab] = useState(initialTab)
  const items = new Set(d.feed_items)
  const tabs = [
    tr('Обзор', 'Overview'),
    (d.feed_items ? tr('Лента · ', 'Feed · ') : tr('Файлы · ', 'Files · ')) + d.files.length,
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
    [tr('Использовано локально', 'Reused locally'), bytes(d.reused_bytes)],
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
        {tab === 0 && d.signatures?.length === 0 && (
          <div role="alert">
            {tr('Не удалось подтвердить подписи BEP 35', 'No BEP 35 signature could be verified')}
          </div>
        )}
        {tab === 0 &&
          d.signatures?.map((signature, i) => (
            <div key={i}>
              <span>{tr('Подпись BEP 35', 'BEP 35 signature')}</span>
              <code style={{ overflowWrap: 'anywhere' }}>{signature}</code>
            </div>
          ))}
        {tab === 0 && d.update_host && (
          <div>
            <span>BEP 39</span>
            <button onClick={follow}>
              {tr('Следить за обновлениями на', 'Follow updates at')} {d.update_host}
            </button>
          </div>
        )}
        {tab === 1 &&
          d.files.map(([name, total, done], i) => (
            <div key={i}>
              <strong title={name}>{name}</strong>
              {bytes(done)} {tr('из', 'of')} {bytes(total)} ·{' '}
              {total ? Math.floor((done * 100) / total) : 100}%
              {done === total && items.has(i) && (
                <button onClick={() => addFeedItem(i)}>{tr('Добавить', 'Add torrent')}</button>
              )}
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
