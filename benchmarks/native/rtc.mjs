import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { join } from 'node:path'

import { Server } from '../../packages/node/dist/tracker.js'

const args = process.argv.slice(2)
if (args.some((arg) => /^(?:--backend=)?(?:rtc|both)$/.test(arg))) process.env.ZT_RTC_BUILD = '1'
const tracker = new Server({ http: false, udp: false, ws: true, stats: false, interval: 25000 })
tracker.listen(0, '127.0.0.1')
await once(tracker, 'listening')
try {
  const url = `ws://127.0.0.1:${tracker.http.address().port}`
  const child = spawn('python3', [join(import.meta.dirname, 'rtc.py'), url, ...args], {
    stdio: 'inherit',
    env: { ...process.env, ZT_RUST_NATIVE_ONLY: '1' },
  })
  const [code] = await once(child, 'exit')
  process.exitCode = code ?? 1
} finally {
  tracker.close()
}
