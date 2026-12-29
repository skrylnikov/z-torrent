import { Resolver } from 'node:dns/promises'
import { isIP } from 'node:net'

const MAX_PENDING_HOSTS = 32
const TXT_TIMEOUT_MS = 2000
const pending = new Map<string, Promise<string[][]>>()

function lookup(host: string): Promise<string[][]> {
  const active = pending.get(host)
  if (active) return active
  if (pending.size >= MAX_PENDING_HOSTS) return Promise.resolve([])

  const resolver = new Resolver({ timeout: TXT_TIMEOUT_MS, tries: 1 })
  const timer = setTimeout(() => resolver.cancel(), TXT_TIMEOUT_MS)
  timer.unref()
  const records = resolver
    .resolveTxt(host)
    .catch(() => [])
    .finally(() => {
      clearTimeout(timer)
      pending.delete(host)
    })
  pending.set(host, records)
  return records
}

async function preferredUrl(raw: string): Promise<string | null> {
  if (!/^(?:https?|udp):\/\//.test(raw)) return raw
  const udp = raw.startsWith('udp:')
  const url = URL.parse(udp ? 'http:' + raw.slice(4) : raw)
  if (!url) return raw
  const host = url.hostname
  if (!host.includes('.') || isIP(host) || /\.(?:onion|i2p|local|localhost)\.?$/.test(host))
    return raw

  const records = await lookup(host)
  const secure = url.protocol === 'https:'
  const original = Number(url.port || (secure ? 443 : 80))
  let declared = false
  let replacement: string | null = null
  for (const chunks of records) {
    const [key, ...words] = chunks.join('').split(/ +/)
    if (key !== 'BITTORRENT') continue
    declared = true
    for (const word of words) {
      const match = /^(UDP|TCP):([0-9]{1,5})$/.exec(word)
      if (!match) continue
      const port = Number(match[2])
      const useUdp = match[1] === 'UDP'
      if (!port || port > 65535 || (secure && useUdp)) continue
      if (port === original && useUdp === udp) return raw
      // Only repair public endpoints. A path or query may carry a passkey.
      if (
        url.username ||
        url.password ||
        url.search ||
        url.hash ||
        !/^\/(?:announce)?$/.test(url.pathname)
      )
        continue
      const protocol = useUdp ? 'udp:' : secure ? 'https:' : 'http:'
      replacement ??= protocol + '//' + host + ':' + port + url.pathname
    }
  }
  return declared ? replacement : raw
}

/** BEP 34 applies to direct Node.js tracker connections only. */
export async function trackerPreferences(urls: string[]): Promise<string[]> {
  if (process.env['NODE_USE_ENV_PROXY'] === '1' || process.execArgv.includes('--use-env-proxy'))
    return urls
  const preferred = await Promise.all(urls.map((url) => preferredUrl(url).catch(() => url)))
  return [...new Set(preferred.filter((url) => url !== null))]
}
