const el = (id) => document.getElementById(id)
const data = JSON.parse(el('results').textContent)
const number = (value, digits = 0) =>
  value.toLocaleString('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits })
const select = (container, button) => {
  for (const item of container.querySelectorAll('button'))
    item.setAttribute('aria-pressed', String(item === button))
}
let metric = 'speed'
function chart() {
  const run = data[el('machine').value]
  const rows = run.rows
  const speed = metric === 'speed'
  const digits = speed ? 0 : metric === 'time' ? 2 : 3
  const max = Math.max(...rows.map((row) => row[metric].median))
  el('summary').textContent = run.summary[metric]
  el('rounds').textContent = run.rounds
  el('storage').hidden = !run.ioPressure
  el('conditions').textContent = run.conditions
  el('download').href = run.file
  el('unit').textContent = speed
    ? 'MiB/s · higher is better'
    : metric === 'time'
      ? 'Seconds · lower is better'
      : 'CPU ms/MiB · lower is better'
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
    'Use Node.js 24.11+ with optional dependencies enabled. Choose an absolute download directory and pass a magnet or torrent path. Call client.destroy() to stop seeding.',
    repo + 'packages/node#choosing-an-engine',
  ],
  [
    'npm install @z-torrent/node',
    `import { createClient } from '@z-torrent/node'

const client = createClient({ engine: 'js' })
client.on('error', console.error)
const torrent = client.add(process.argv[2])
torrent.once('done', () => client.destroy())`,
    'Pass a torrent path or magnet as the first argument. Install @z-torrent/native to switch the engine to Rust.',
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
    'Add a file input to your page and choose a file to seed. Browser transfers use WebRTC. Peers need a common signaling tracker.',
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
    'Call this function from a Tokio runtime. For other languages, download the C header and shared library from the native release.',
    'https://crates.io/crates/ztorrent-rust',
  ],
]
for (const [i, button] of Array.from(el('runtimes').children).entries()) {
  button.onclick = () => {
    select(el('runtimes'), button)
    const [cmd, code, hint, url] = examples[i]
    el('cmd').textContent = cmd
    el('code').textContent = code
    el('hint').textContent = hint
    el('guide').href = url
    el('copy').textContent = 'Copy'
  }
}
el('runtimes').firstElementChild.click()
el('copy').onclick = async () => {
  try {
    await navigator.clipboard.writeText(el('cmd').textContent)
    el('copy').textContent = 'Copied'
  } catch {
    const range = document.createRange()
    range.selectNodeContents(el('cmd'))
    const selection = window.getSelection()
    selection.removeAllRanges()
    selection.addRange(range)
    el('copy').textContent = 'Selected'
  }
}

// Draw once. The curved rows represent peers exchanging pieces around a swarm.
function swarm() {
  const ctx = document.querySelector('canvas').getContext('2d')
  ctx.scale(2, 2)
  ctx.translate(340, 263)
  const tau = 2 * Math.PI
  const dot = (x, y, r, color) => {
    ctx.fillStyle = color
    ctx.beginPath()
    ctx.arc(x, y, r, 0, tau)
    ctx.fill()
  }
  const point = (a, b) => {
    const radius = 190 + Math.cos(b) * 63 + Math.sin(3 * a) * 19
    const x = radius * Math.cos(a)
    const y = radius * Math.sin(a)
    const z = 80 * Math.sin(b) + 75 * Math.sin(a * 2 + 0.6)
    return [x * 0.91 + y * 0.42, y * 0.65 - x * 0.3 + z * 0.7, y * 0.7 - z * 0.6]
  }
  const dots = []
  for (let i = 0; i < 196; i++) {
    for (let j = 0; j < 39; j++) {
      const a = (tau * i) / 196,
        b = (tau * j) / 39 + a * 1.5
      dots.push([...point(a, b), i, j])
    }
  }
  for (const [x, y, z, i, j] of dots.sort((a, b) => a[2] - b[2])) {
    const d = (z + 280) / 560
    const bright = j % 13 === 0 || (i * 37 + j * 23) % 113 === 0
    dot(
      x,
      y,
      bright ? 2.45 : 1.05 + 1.25 * d,
      bright
        ? 'rgba(190,255,109,' + (0.4 + 0.6 * d) + ')'
        : 'hsla(' + (232 - 38 * d) + ',98%,' + (56 + 20 * d) + '%,' + (0.22 + 0.76 * d) + ')'
    )
  }
  for (const [i, j] of [
    [5, 99],
    [46, 146],
    [74, 169],
    [25, 128],
  ]) {
    const [x, y] = point((tau * i) / 196, Math.PI)
    const [u, v] = point((tau * j) / 196, Math.PI)
    ctx.strokeStyle = '#c5ff9888'
    ctx.beginPath()
    ctx.moveTo(x, y)
    ctx.quadraticCurveTo(35, -20, u, v)
    ctx.stroke()
    for (const [a, b] of [
      [x, y],
      [u, v],
    ]) {
      dot(a, b, 13, '#c7ff8430')
      dot(a, b, 7, '#caff8e')
      dot(a, b, 3, '#0b1120')
    }
  }
}
swarm()
