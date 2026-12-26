const isRussian = document.documentElement.lang === 'ru'
const localize = (en, ru) => (isRussian ? ru : en)
const el = (id) => document.getElementById(id)
const data = JSON.parse(el('results').textContent)
const number = (value, digits = 0) =>
  value.toLocaleString(localize('en-US', 'ru-RU'), {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  })
const select = (container, button) => {
  for (const item of container.querySelectorAll('button'))
    item.setAttribute('aria-pressed', String(item === button))
}
let metric = 'speed'
function chart() {
  const run = data[el('machine').value]
  const rows = run.rows
  const memory = el('metrics').querySelector('[data-key="rss"]')
  memory.hidden = !rows[0].rss
  if (memory.hidden && metric === 'rss') {
    metric = 'speed'
    select(el('metrics'), el('metrics').firstElementChild)
  }
  const speed = metric === 'speed'
  const digits = metric === 'rss' ? 1 : speed ? 0 : metric === 'time' ? 2 : 3
  const max = Math.max(...rows.map((row) => row[metric].median))
  el('summary').textContent = run.summary[metric]
  el('rounds').textContent = run.rounds
  el('conditions').textContent = run.conditions
  el('download').href = run.file
  el('unit').textContent =
    metric === 'rss'
      ? localize('Peak RSS · MiB', 'Пиковый RSS · МиБ')
      : speed
        ? localize('MiB/s · higher is better', 'МиБ/с · больше — лучше')
        : metric === 'time'
          ? localize('Seconds · lower is better', 'Секунды · меньше — лучше')
          : localize('CPU ms/MiB · lower is better', 'мс CPU/МиБ · меньше — лучше')
  el('chart').replaceChildren()
  for (const row of rows.toSorted(
    (a, b) => (speed ? -1 : 1) * (a[metric].median - b[metric].median)
  )) {
    const line = document.createElement('div')
    line.className = 'row' + (row.id.startsWith('node') || row.id === 'rust-native' ? ' zt' : '')
    line.append(row.label)
    const bar = document.createElement('div')
    bar.className = 'track'
    const fill = document.createElement('div')
    fill.style.width = (row[metric].median / max) * 100 + '%'
    bar.append(fill)
    const amount = document.createElement('span')
    amount.textContent = number(row[metric].median, digits)
    const range = document.createElement('small')
    range.textContent = row[metric].range.map((x) => number(x, digits)).join('–')
    line.append(bar, amount, range)
    el('chart').append(line)
  }
}
el('machine').onchange = chart
for (const button of el('metrics').children)
  button.onclick = () => {
    metric = button.dataset.key
    select(el('metrics'), button)
    chart()
  }
chart()

const repo = 'https://github.com/skrylnikov/z-torrent/tree/main/'
const examples = [
  [
    'npm install @z-torrent/node @z-torrent/native',
    `import { createClient } from '@z-torrent/node/native'

const client = createClient({
  native: { root: '/absolute/path/to/downloads' }
})
client.on('error', console.error)
client.add(process.argv[2])`,
    localize(
      'Run the Rust engine from Node.js 24.11 or later. Set an absolute download path and pass a magnet link or torrent file as the first argument.',
      'Запустите движок Rust из Node.js 24.11 или новее. Укажите абсолютный путь к папке загрузок и передайте magnet-ссылку или торрент-файл первым аргументом.'
    ),
    repo + 'packages/node#choosing-an-engine',
  ],
  [
    'npm install @z-torrent/node',
    `import { createClient } from '@z-torrent/node'

const client = createClient({ engine: 'js' })
client.on('error', console.error)
const torrent = client.add(process.argv[2])
torrent.once('done', () => client.destroy())`,
    localize(
      'Pass a magnet link or torrent path as the first argument. This example stops seeding as soon as the download finishes.',
      'Передайте magnet-ссылку или путь к торрент-файлу первым аргументом. В этом примере раздача прекратится сразу после загрузки.'
    ),
    repo + 'packages/node',
  ],
  [
    'npm install @z-torrent/browser',
    `import { ZTorrent } from '@z-torrent/browser/standalone'

const client = new ZTorrent()
client.on('error', console.error)
const file = document.querySelector('input[type=file]')
file.onchange = () => {
  if (file.files.length) {
    client.seed(file.files[0], t => console.log(t.magnetURI))
  }
}`,
    localize(
      'Add a file input to your page and choose a file to seed. Browser transfers use WebRTC. Peers need a common signaling tracker.',
      'Добавьте на страницу поле выбора файла и выберите файл для раздачи. Браузеры обмениваются данными по WebRTC. Пирам нужен общий сигнальный трекер.'
    ),
    repo + 'packages/browser',
  ],
  [
    'cargo add ztorrent-rust',
    `use ztorrent_rust::{Client, Error};

async fn download() -> Result<(), Error> {
    let client = Client::builder()
        .download_dir("./downloads").build().await?;
    let torrent = client.add_file("example.torrent").await?;
    torrent.wait().await?;
    client.close().await;
    Ok(())
}`,
    localize(
      'Call this function from a Tokio runtime. For other languages, download the C header and shared library from the native release.',
      'Вызовите функцию в среде Tokio. Для других языков скачайте заголовочный файл C и динамическую библиотеку из релиза native.'
    ),
    'https://crates.io/crates/ztorrent-rust',
  ],
]
function highlight(code) {
  const tokens =
    /'[^']*'|"[^"]*"|\b(?:import|from|const|new|if|use|async|fn|let|await)\b|=>|->|\b[A-Z]\w*|\b\w+(?=\()|\b\d+\b/g
  const block = el('code')
  block.replaceChildren()
  let offset = 0
  for (const match of code.matchAll(tokens)) {
    const word = match[0]
    const span = document.createElement('span')
    span.className = /^['"]/.test(word)
      ? 'literal'
      : /^[A-Z0-9]/.test(word)
        ? 'type'
        : code[match.index + word.length] === '('
          ? 'call'
          : 'keyword'
    span.textContent = word
    block.append(code.slice(offset, match.index), span)
    offset = match.index + word.length
  }
  block.append(code.slice(offset))
}

for (const [i, button] of Array.from(el('runtimes').children).entries()) {
  button.onclick = () => {
    select(el('runtimes'), button)
    const [cmd, code, hint, url] = examples[i]
    el('cmd').textContent = cmd
    highlight(code)
    el('hint').textContent = hint
    el('guide').href = url
    el('copy').textContent = localize('Copy', 'Копировать')
  }
}
el('runtimes').firstElementChild.click()
el('copy').onclick = async () => {
  try {
    await navigator.clipboard.writeText(el('cmd').textContent)
    el('copy').textContent = localize('Copied', 'Скопировано')
  } catch {
    const range = document.createRange()
    range.selectNodeContents(el('cmd'))
    const selection = window.getSelection()
    selection.removeAllRanges()
    selection.addRange(range)
    el('copy').textContent = localize('Selected', 'Выделено')
  }
}
