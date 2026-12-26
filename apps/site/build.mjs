import { copyFile, mkdir, readFile, writeFile } from 'node:fs/promises'
import { fileURLToPath } from 'node:url'

import { buildScenarios } from './scenarios.mjs'

process.chdir(fileURLToPath(new URL('.', import.meta.url)))
const linux = 'Ubuntu 26.04.1 VM, Ryzen 7 7735HS, 4 vCPUs, 7.7 GiB RAM. Docker with loopback only.'
const runs = [
  ['release-0.3.0-m3-pro', 'Apple M3 Pro', 512, 5, 'macOS 27.3, 18 GiB RAM.'],
  ['release-0.2.0-linux-tmpfs-2048', 'Linux VM', 2048, 7, linux],
  ['release-0.2.0-linux-tmpfs-512', 'Linux VM', 512, 7, linux],
  ['release-0.2.0-linux-512', 'Linux VM', 512, 7, linux],
  [
    'release-0.2.0-m3-pro',
    'Apple M3 Pro',
    512,
    7,
    'macOS 27.3, 18 GiB RAM. Swap-outs did not increase during this series.',
  ],
]
const english = []
const russian = []
await mkdir('dist', { recursive: true })
for (const [name, host, mib, rounds, system] of runs) {
  const source = '../../benchmarks/native/' + name + '.json'
  const file = name + '.json'
  const report = JSON.parse(await readFile(source))
  const fresh = name.startsWith('release-0.3.0-')
  const tmpfs = report.storage === 'tmpfs'
  if (tmpfs !== name.includes('-tmpfs-')) throw Error('Storage type mismatch')
  if (tmpfs && report.swap_out_pages !== 0) throw Error('Check swap activity')
  const size = report.bytes / 2 ** 20
  const summarize = (values) => {
    if (!values.every((x) => Number.isFinite(x) && x > 0)) throw Error('Invalid sample')
    const sorted = values.toSorted((a, b) => a - b)
    const middle = Math.floor(sorted.length / 2)
    const median = sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2
    return { median, range: [sorted[0], sorted.at(-1)] }
  }
  const labels = {
    'rust-native': 'Z-Torrent · Rust via C',
    'node-rust': 'Z-Torrent · Node + Rust',
    node: 'Z-Torrent · Node JS',
    rakshasa: 'Rakshasa libTorrent',
    rasterbar: 'Rasterbar · default',
    'rasterbar-tuned': 'Rasterbar · tuned',
    webtorrent: 'WebTorrent',
  }
  if (report.bytes !== mib * 2 ** 20 + 17 || report.piece !== 262144)
    throw Error('Review test conditions')
  const rows = Object.entries(labels).map(([id, label]) => {
    const samples = report.samples[id]
    if (samples.length !== rounds) throw Error('Unexpected round count')
    return {
      id,
      label,
      rss: fresh ? summarize(samples.map((r) => r.receiver_peak_rss_bytes / 2 ** 20)) : undefined,
      speed: summarize(samples.map((r) => size / r.elapsed)),
      cpu: summarize(samples.map((r) => ((r.upload_cpu + r.download_cpu) * 1000) / size)),
      time: summarize(samples.map((r) => r.seed_setup + r.elapsed)),
    }
  })
  const byId = Object.fromEntries(rows.map((row) => [row.id, row]))
  const speed = Math.round(byId['node-rust'].speed.median).toLocaleString('en-US')
  const jsSpeed = Math.round(byId.node.speed.median).toLocaleString('en-US')
  const ratio = (byId['node-rust'].speed.median / byId.node.speed.median).toFixed(2)
  const cpu = byId['node-rust'].cpu.median.toFixed(3)
  const jsCpu = byId.node.cpu.median.toFixed(3)
  const elapsed = byId['node-rust'].time.median.toFixed(2)
  const jsElapsed = byId.node.time.median.toFixed(2)
  const sizeLabel = mib === 2048 ? '2 GiB' : mib + ' MiB'
  const storage = tmpfs
    ? 'Both files lived in Linux tmpfs with swap disabled. The clients used their normal file APIs.'
    : 'Both files used disk-backed storage with uncontrolled cache residency.'
  english.push({
    file,
    rows,
    rounds,
    label: [
      fresh ? 'JS 0.3.0 · Rust 0.2.0' : 'JS 0.2.0 · Rust 0.1.0',
      host,
      tmpfs ? 'RAM (tmpfs)' : 'Disk',
      sizeLabel,
    ].join(' · '),
    summary: {
      speed:
        Number(ratio) < 1
          ? `The JavaScript engine reached ${jsSpeed} MiB/s versus ${speed} MiB/s with Rust in Node.js. See CPU cost for the work each engine performed per MiB.`
          : `The Node.js client with Rust reached ${speed} MiB/s. That’s ${ratio}× the median throughput of the JavaScript engine (${jsSpeed} MiB/s).`,
      rss: 'Peak resident memory of the receiving process, including its runtime and resident file mappings. Each bar is the median of five process peaks.',
      cpu: `The Node.js pair used ${cpu} ms of CPU time per MiB with Rust and ${jsCpu} ms with JavaScript. This includes work on both peers during transfer.`,
      time: `Seed preparation plus transfer took ${elapsed} s with Rust in Node.js and ${jsElapsed} s with JavaScript. Each sample adds the two intervals before taking the median.`,
    },
    conditions: `${system} ${storage} ${sizeLabel} + 17 bytes. One warm-up and ${rounds} measured rounds per client. All ${(rounds + 1) * rows.length} transfers passed SHA-256 verification.`,
  })
  const ruNumber = (n) => n.toLocaleString('ru-RU')
  const ruSpeed = ruNumber(Math.round(byId['node-rust'].speed.median))
  const ruJsSpeed = ruNumber(Math.round(byId.node.speed.median))
  const ruSize = mib === 2048 ? '2 ГиБ' : mib + ' МиБ'
  const machine =
    host === 'Linux VM'
      ? 'Виртуальная машина с Ubuntu 26.04.1, Ryzen 7 7735HS, 4 виртуальных ядра, 7,7 ГиБ ОЗУ. Docker, только интерфейс loopback.'
      : fresh
        ? 'macOS 27.3, 18 ГиБ ОЗУ.'
        : 'macOS 27.3, 18 ГиБ ОЗУ. Во время замеров счётчик выгрузок в swap не вырос.'
  const files = tmpfs
    ? 'Оба файла находились в tmpfs, подкачка отключена. Клиенты работали через обычный файловый API.'
    : 'Оба файла находились на диске. Содержимое кеша не контролировалось.'
  russian.push({
    file,
    rounds,
    rows: rows.map((row) => ({
      ...row,
      label: row.label
        .replace('default', 'стандартный')
        .replace('tuned', 'оптимизированный')
        .replace('via C', 'через C'),
    })),
    label: [
      fresh ? 'JS 0.3.0 · Rust 0.2.0' : 'JS 0.2.0 · Rust 0.1.0',
      host === 'Linux VM' ? 'ВМ Linux' : host,
      tmpfs ? 'ОЗУ (tmpfs)' : 'Диск',
      ruSize,
    ].join(' · '),
    summary: {
      speed: `Скорость клиента Node.js с движком на Rust составила ${ruSpeed} МиБ/с, с движком на JavaScript — ${ruJsSpeed} МиБ/с. Отношение медианных скоростей — ${ratio.replace('.', ',')}.`,
      rss: 'Пиковая резидентная память процесса приёма, включая среду выполнения и резидентные страницы файлов. На графике медианы пяти пиков.',
      cpu: `На передачу одного МиБ оба процесса Node.js суммарно потратили ${cpu.replace('.', ',')} мс процессорного времени с Rust и ${jsCpu.replace('.', ',')} мс с JavaScript.`,
      time: `Подготовка раздачи и передача в Node.js заняли ${elapsed.replace('.', ',')} с (Rust) и ${jsElapsed.replace('.', ',')} с (JavaScript). Для каждого замера оба интервала сложили, затем нашли медиану.`,
    },
    conditions: `${machine} ${files} Размер файла — ${ruSize} + 17 байт. Один прогрев и ${rounds} замеров для каждого клиента. Все ${(rounds + 1) * rows.length} передач прошли проверку SHA-256.`,
  })
  await copyFile(source, 'dist/' + file)
}
const scenarios = await buildScenarios()
const template = await readFile('index.html', 'utf8')
const translations = JSON.parse(await readFile('ru.json', 'utf8'))
const unused = new Set(Object.keys(translations))
function translate(value) {
  const key = value.trim().replace(/\s+/g, ' ')
  if (!Object.hasOwn(translations, key)) return value
  unused.delete(key)
  return value.replace(value.trim(), translations[key])
}
const localized = template
  .replace(/>([^<>]+)</g, (_, text) => '>' + translate(text) + '<')
  .replace(
    /(content|aria-label|alt)="([^"]+)"/g,
    (_, attr, value) => attr + '="' + translate(value) + '"'
  )
  .replace('<html lang="en">', '<html lang="ru">')
if (unused.size) throw Error('Outdated translations: ' + [...unused].join(', '))
for (const [file, page, data] of [
  ['index.html', template, english],
  ['ru.html', localized, russian],
]) {
  const ru = file === 'ru.html'
  const html = page
    .replaceAll('{{canonical}}', 'https://z-torrent.xyz/' + (ru ? file : ''))
    .replaceAll('{{other}}', ru ? 'en' : 'ru')
    .replace('{{switchUrl}}', ru ? './' : 'ru.html')
    .replace('{{switchLabel}}', ru ? 'English' : 'Русский')
    .replace('{{scenarios}}', scenarios(ru))
    .replace('{{rows}}', JSON.stringify(data))
    .replace('{{defaultFile}}', data[0].file)
    .replace('{{defaultSummary}}', data[0].summary.speed)
    .replace('{{rounds}}', data[0].rounds)
    .replace(
      '{{machines}}',
      data.map((d, i) => `<option value="${i}">${d.label}</option>`).join('')
    )
    .replaceAll('{{repo}}', 'https://github.com/skrylnikov/z-torrent')
  await writeFile('dist/' + file, html)
}
await copyFile('../../LICENSE', 'dist/LICENSE.txt')
for (const file of [
  'style.css',
  'app.js',
  'demo.js',
  'sintel-demo.torrent',
  'icon.svg',
  'desktop.webp',
  'server.webp',
  'share.png',
])
  await copyFile(file, 'dist/' + file)

for (const file of ['z-torrent.min.js', 'sw.min.js']) {
  await copyFile('../../packages/browser/dist/' + file, 'dist/' + file)
}
