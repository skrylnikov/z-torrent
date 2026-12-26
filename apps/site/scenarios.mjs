import { copyFile, readFile } from 'node:fs/promises'

const names = {
  swarm: 'netem-swarm-clients-linux',
  rotation: 'netem-rotation-comparison-linux',
  stress: 'netem-stress-linux',
  js: 'netem-js-stress-linux',
  memory: 'client-memory-linux',
  rtc: 'rtc-clients-macos-linux',
}

function median(values, count = 3) {
  if (values.length !== count || !values.every(Number.isFinite))
    throw Error('Invalid benchmark series')
  const sorted = values.toSorted((a, b) => a - b)
  return (sorted[Math.floor((count - 1) / 2)] + sorted[Math.floor(count / 2)]) / 2
}

function phase({ stress: { samples, start, end } }, index) {
  const nearest = (time) =>
    samples.reduce((a, b) => (Math.abs(a[0] - time) <= Math.abs(b[0] - time) ? a : b))
  const points = [start - 2, start, end, end + 4]
  const a = nearest(points[index])
  const b = nearest(points[index + 1])
  return ((b[2] - a[2]) * 8e-6) / (b[0] - a[0])
}

export async function buildScenarios() {
  const data = {}
  for (const [key, name] of Object.entries(names)) {
    const path = '../../benchmarks/native/' + name + '.json'
    data[key] = JSON.parse(await readFile(path))
    await copyFile(path, 'dist/' + name + '.json')
  }
  return (ru) => {
    const t = (en, russian) => (ru ? russian : en)
    const n = (value, digits = 1) => {
      if (!Number.isFinite(value)) throw Error('Missing measurement')
      return value.toLocaleString(t('en-US', 'ru-RU'), {
        minimumFractionDigits: digits,
        maximumFractionDigits: digits,
      })
    }
    const table = (
      labels,
      rows
    ) => `<div class="matrix" tabindex="0" role="region" aria-label="${labels.join(' · ')}"><table>
      <thead><tr>${labels.map((label) => `<th scope="col">${label}</th>`).join('')}</tr></thead>
      <tbody>${rows.map(([label, ...cells]) => `<tr><th scope="row">${label}</th>${cells.map((cell) => `<td>${cell}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`
    const panels = []
    function panel(keys, title, note, body) {
      panels.push(`<details id="test-${keys[0]}" ${panels.length ? '' : 'open'}><summary>${title}</summary><p>${note}</p>${body}
        <div class="links">${keys.map((key) => `<a download href="${names[key]}.json">${t('Samples', 'Замеры')} · ${key} ↓</a>`).join('')}</div></details>`)
    }
    const clients = ['native', 'rasterbar', 'transmission']
    const headers = ['Z-Torrent', 'libtorrent', 'Transmission']
    const mbps = t('Mbit/s', 'Мбит/с')
    const mib = t('MiB', 'МиБ')
    panel(
      ['swarm'],
      t('10–80 slow seeds', '10–80 медленных сидов'),
      t(
        'Linux, 100 Mbit/s, 44 ms RTT. Each seed uploads at 1–10 Mbit/s. Median of three 32 MiB downloads. Each cell shows overall speed including startup, then speed between 10% and 80% of received payload. The middle interval can include duplicates.',
        'Linux, 100 Мбит/с, RTT 44 мс. Каждый сид отдаёт от 1 до 10 Мбит/с. Медианы трёх загрузок по 32 МиБ. В ячейке сначала скорость с учётом старта, затем скорость на участке 10–80% принятых данных, включая возможные дубли.'
      ),
      table(
        [t('Seeds', 'Сиды') + ' · ' + mbps, ...headers],
        [10, 20, 40, 80].map((count) => {
          const run = data.swarm[count]
          if (run.seeds !== count || run.netem.mbps !== 100 || run.bytes !== 32 * 2 ** 20 + 17)
            throw Error('Unexpected swarm profile')
          return [
            count,
            ...clients.map((client) => {
              const rows = run.samples.filter((row) => row.receiver === client)
              return ['mbps', 'middle_mbps']
                .map((key) => n(median(rows.map((row) => row[key]))))
                .join(' / ')
            }),
          ]
        })
      )
    )
    panel(
      ['rotation'],
      t('Choosing from 500 peers', 'Выбор из 500 пиров'),
      t(
        'The first 48 seeds serve at 1 Mbit/s each. 128 MiB, 100 Mbit/s link, 44 ms RTT. Median of three runs with each peer cap. Overall / active throughput starts at session creation / first payload sent. Transmission 4.1.1 waited about 10.5 s for data. libtorrent 2.0.12.',
        'Первые 48 сидов отдают по 1 Мбит/с. Файл 128 МиБ, канал 100 Мбит/с, RTT 44 мс. Медианы трёх запусков с каждым лимитом пиров. Первая скорость учитывает запуск сессии, вторая считается от отправки первых данных. Transmission 4.1.1 ждал их около 10,5 с. Версия libtorrent — 2.0.12.'
      ),
      table(
        [t('Peer cap', 'Лимит пиров') + ' · ' + mbps, ...headers],
        [
          ['late', 48],
          ['wide', 200],
        ].map(([key, limit]) => [
          limit,
          ...clients.map((client) => {
            const run = data.rotation[key + '-' + client]
            if (run.limit !== limit || run.candidates !== 500) throw Error('Unexpected peer cap')
            return ['mbps', 'active_mbps']
              .map((field) => n(median(run.trials.map((row) => row[field]))))
              .join(' / ')
          }),
        ])
      )
    )
    const events = [
      ['control', t('Control', 'Без изменений')],
      ['disconnect', t('Fast seeds leave', 'Уход быстрых сидов')],
      ['loss', t('1% loss', 'Потери 1%')],
      ['latency', t('RTT to 240 ms', 'RTT до 240 мс')],
      ['bandwidth', t('Cap at 25 Mbit/s', 'Лимит 25 Мбит/с')],
    ]
    panel(
      ['stress', 'js'],
      t('200 peers on an unstable link', '200 пиров и нестабильная сеть'),
      t(
        'Linux, 100 Mbit/s, 44 ms RTT. Median received rates for 2 s before, 4 s during and 4 s after a change. Disconnected seeds stay offline. Three trials per event. Rust used 256 MiB files, JS used 128 MiB.',
        'Linux, 100 Мбит/с, RTT 44 мс. Медианная скорость приёма за 2 с до события, 4 с во время и 4 с после. Отключённые сиды не возвращаются. По три запуска на событие. Файлы для Rust — 256 МиБ, для JS — 128 МиБ.'
      ),
      table(
        [
          t('Event', 'Событие') + ' · ' + mbps,
          t('Before', 'До'),
          t('During', 'Во время'),
          t('After', 'После'),
        ],
        events.flatMap(([key, label]) => {
          const rows = data.stress[key].trials
          const summary = data.js[key].summary
          return [
            [
              label + ' · Rust',
              ...[0, 1, 2].map((i) => n(median(rows.map((row) => phase(row, i))))),
            ],
            [label + ' · JS', ...['before', 'during', 'after'].map((field) => n(summary[field]))],
          ]
        })
      )
    )
    const stages = [
      [0, 0],
      [100, 0],
      [500, 0],
      [1000, 0],
      [1000, 100],
      [1000, 500],
      [1000, 1000],
    ]
    panel(
      ['memory'],
      t('Memory with 1,000 torrents', 'Память при 1 000 торрентах'),
      t(
        'Linux, Z-Torrent Rust 0.2.0 and libtorrent-rasterbar 2.0.12. Median process RSS including Python across three independent runs. Each torrent has one 16 KiB piece. Both clients allow 2,000 connections. Peers connect over local TCP and withhold data. The peer simulator runs separately.',
        'Linux, Z-Torrent Rust 0.2.0 и libtorrent-rasterbar 2.0.12. Медиана RSS процесса вместе с Python по трём независимым запускам. В каждом торренте одна часть на 16 КиБ. Лимит обоих клиентов — 2 000 соединений. Пиры подключены по локальному TCP без передачи данных. Симулятор пиров работает в отдельном процессе.'
      ),
      table(
        [
          t('Torrents', 'Торренты'),
          t('Peers', 'Пиры'),
          'Z-Torrent · ' + mib,
          'libtorrent · ' + mib,
        ],
        stages.map(([jobs, peers], index) => [
          jobs,
          peers,
          ...['ztorrent', 'libtorrent'].map((client) =>
            n(
              median(
                data.memory[client].map((run) => {
                  const sample = run[index]
                  if (sample.jobs !== jobs || sample.peers !== peers || !(sample.rss_bytes > 0))
                    throw Error('Invalid memory sample')
                  return sample.rss_bytes / 2 ** 20
                })
              )
            )
          ),
        ])
      )
    )
    const trials = data.rtc.trials
    if (
      trials.some(
        (r) => r.error || r.wireBytes.length !== r.peers || r.wireBytes.some((x) => x <= 0)
      )
    )
      throw Error('Invalid RTC trial')
    const profiles = [
      [1, 0, 0, 3],
      [4, 0, 0, 3],
      [1, 100, 0, 2],
      [1, 100, 1, 2],
    ]
    panel(
      ['rtc'],
      t('WebRTC from macOS to Linux', 'WebRTC с macOS на Linux'),
      t(
        'Linux Chromium 158, Rust seeds, WebTorrent 3.0.21. Direct UDP was unavailable. The SSH bridge had a 48 ms median echo time. Rates exclude startup. Three runs at baseline and two with added delay. With loss, the first 6 MiB Z-Torrent run timed out at 70 s. Both clients then used 1 MiB.',
        'Chromium 158 на Linux, сиды Rust, WebTorrent 3.0.21. Прямой UDP был недоступен. Медиана времени ответа по SSH — 48 мс. Скорость без старта. Три повтора на обычном маршруте и два с задержкой. При потерях первая загрузка 6 МиБ в Z-Torrent превысила лимит 70 с. Затем оба клиента проверили на 1 МиБ.'
      ),
      table(
        [
          t('Seeds', 'Сиды'),
          t('Added RTT', 'Добавка к RTT'),
          t('Loss', 'Потери'),
          'Z-Torrent · ' + mib + t('/s', '/с'),
          'WebTorrent · ' + mib + t('/s', '/с'),
        ],
        profiles.map(([peers, delay, loss, count]) => [
          peers,
          delay + ' ' + t('ms', 'мс'),
          loss + '%',
          ...['zt', 'webtorrent'].map((client) =>
            n(
              median(
                trials
                  .filter(
                    (r) =>
                      !r.playback &&
                      r.client === client &&
                      r.peers === peers &&
                      (r.addedRttMs ?? 0) === delay &&
                      (r.lossPct ?? 0) === loss
                  )
                  .map((r) => r.mib_s),
                count
              ),
              3
            )
          ),
        ])
      ) +
        `<p>${t('12 s video, 720p, 30 fps. One playback per client with 100 ms added RTT. Startup begins with the first data.', 'Ролик 12 с, 720p, 30 кадров/с. По одному просмотру с добавкой 100 мс к RTT. Старт отсчитывается от первых данных.')}</p>` +
        table(
          [
            t('Client', 'Клиент'),
            t('Seeds', 'Сиды'),
            t('Start, ms', 'Старт, мс'),
            t('Stalls', 'Паузы'),
            t('Stalled, ms', 'Паузы, мс'),
          ],
          trials
            .filter((r) => r.playback)
            .map(({ client, peers, playback: p }) => [
              client === 'zt' ? 'Z-Torrent' : 'WebTorrent',
              peers,
              p.startup_ms,
              p.stalls,
              p.stalled_ms,
            ])
        )
    )
    return panels.join('')
  }
}
