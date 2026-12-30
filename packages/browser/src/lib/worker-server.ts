import { normalizeSwResponseContentType } from '@z-torrent/core/utils/streaming-mime'

const DOCUMENT_TIMEOUT = 15000
const ASSET_TIMEOUT = 30000
// Cache version — BUMP this when changing SW caching logic, response handling,
// or any behavior that cached responses depend on. Old caches are cleaned on activate.
const CACHE_VERSION = 9
const CACHE_NAME = `z-torrent-v${CACHE_VERSION}`
/** Window clients with an active cancel/keepalive fetch (tab owns z-torrent). */
const activeClients = new Set<string>()

const sw = self as unknown as ServiceWorkerGlobalScope

sw.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((names) =>
        Promise.all(
          names
            .filter((name) => /^z-torrent-v\d+$/.test(name) && name !== CACHE_NAME)
            .map((name) => caches.delete(name))
        )
      )
  )
})

export function handleFetch(event: FetchEvent): Response | Promise<Response> | null {
  let { url } = event.request
  const scope = sw.registration.scope

  if (!url.includes(scope + 'z-torrent/')) {
    const rewritten = rewriteRootRelativePath(event.request)
    if (!rewritten) return null
    url = rewritten
  }

  if (url.includes(scope + 'z-torrent/keepalive/')) {
    return new Response()
  }
  if (url.includes(scope + 'z-torrent/cancel/')) {
    const clientId = event.clientId
    activeClients.add(clientId)
    return new Response(
      new ReadableStream({
        cancel() {
          activeClients.delete(clientId)
        },
      })
    )
  }

  return serveFromCache(event, url).catch((err: unknown) => {
    console.warn(
      '[z-torrent SW] 503 "Service unavailable" — serveFromCache rejected:',
      err instanceof Error ? err.message : err,
      'url=',
      url
    )
    return new Response('Service unavailable', { status: 503 })
  })
}

const CLIENT_RETRY_DELAY = 50
const CLIENT_RETRY_ATTEMPTS = 10

const ZT_HASH_RE = /\/z-torrent\/([a-f0-9]{40}(?:[a-f0-9]{24})?)\//i

function zTorrentPathPrefix(scopeUrl: URL): string {
  let base = scopeUrl.pathname
  if (!base.endsWith('/')) base += '/'
  return `${base}z-torrent/`
}

function rewriteRootRelativePath(request: Request): string | null {
  const referrer = request.referrer
  if (!referrer) return null

  const match = referrer.match(ZT_HASH_RE)
  if (!match) return null

  const hash = match[1]
  const scope = sw.registration.scope

  try {
    const reqUrl = new URL(request.url)
    const scopeUrl = new URL(scope)
    if (reqUrl.origin !== scopeUrl.origin) return null
    if (!reqUrl.pathname.startsWith('/')) return null

    const ztPrefix = zTorrentPathPrefix(scopeUrl)
    if (reqUrl.pathname.startsWith(ztPrefix)) return null

    const newPath = `${scope}z-torrent/${hash}${reqUrl.pathname}`
    return new URL(newPath, request.url).href
  } catch {
    return null
  }
}

async function serveFromCache(event: FetchEvent, url?: string): Promise<Response> {
  const requestUrl = url ?? event.request.url
  if (event.request.method !== 'GET' || event.request.headers.has('range')) {
    return serve(event, requestUrl)
  }
  const cacheKey = new Request(requestUrl)
  const cache = await caches.open(CACHE_NAME)
  const cached = await cache.match(cacheKey)
  if (cached) return cached

  const response = await serve(event, requestUrl)

  if (
    response.status === 200 &&
    !/\bno-store\b/i.test(response.headers.get('cache-control') ?? '')
  ) {
    const ct = response.headers.get('Content-Type') ?? ''
    const isStream = ct.includes('text/html') && response.body !== null
    if (!isStream) {
      const cloned = response.clone()
      event.waitUntil(cache.put(cacheKey, cloned))
    }
  }

  return response
}

type WindowReply = {
  data: { status: number; headers: Record<string, string>; body: unknown }
  port: MessagePort
}

function releasePort(port: MessagePort): void {
  port.onmessage = null
  port.postMessage(false)
  port.close()
}

function requestFromWindows(
  windows: readonly WindowClient[],
  clientId: string,
  request: object,
  timeout: number
): Promise<WindowReply> {
  return new Promise((resolve, reject) => {
    const ports = new Set<MessagePort>()
    const owner = windows.find((client) => client.id === clientId)
    let fallback: ReturnType<typeof setTimeout> | undefined
    let failure: WindowReply | undefined
    const pending = new Set(windows)
    let missing: ReturnType<typeof setTimeout> | undefined
    const deadline = setTimeout(() => finish(failure), timeout)

    function finish(reply?: WindowReply): void {
      clearTimeout(deadline)
      clearTimeout(missing)
      clearTimeout(fallback)
      for (const port of ports) {
        if (port !== reply?.port) releasePort(port)
      }
      if (reply) resolve(reply)
      else reject(new Error('Client response timeout'))
    }

    function query(client: WindowClient): void {
      const { port1: port, port2 } = new MessageChannel()
      ports.add(port)
      port.onmessage = ({ data }: MessageEvent<WindowReply['data']>): void => {
        port.onmessage = null
        const reply = { data, port }
        if (data.status !== 404 && data.status < 500) return finish(reply)
        // Another window may own this torrent. Keep one error for the all-missing case.
        failure ??= reply
        pending.delete(client)
        if (!pending.size) return finish(failure)
        if (fallback !== undefined) queryOthers()
        // Unrelated windows may have no listener at all.
        if (!missing && ![...pending].some((window) => activeClients.has(window.id))) {
          missing = setTimeout(() => finish(failure), CLIENT_RETRY_DELAY * CLIENT_RETRY_ATTEMPTS)
        }
      }
      client.postMessage(request, [port2])
    }

    function queryOthers(): void {
      clearTimeout(fallback)
      fallback = undefined
      for (const client of windows) if (client !== owner) query(client)
    }

    if (owner) {
      query(owner)
      // A controlled tab may have no BrowserServer listener.
      if (windows.length > 1) fallback = setTimeout(queryOthers, CLIENT_RETRY_DELAY)
    } else {
      queryOthers()
    }
  })
}

async function serve(event: FetchEvent, url?: string): Promise<Response> {
  const { request } = event
  const { method, destination } = request
  const requestUrl = url ?? event.request.url

  let clientlist = await sw.clients.matchAll({
    type: 'window',
    includeUncontrolled: true,
  })

  if (clientlist.length === 0) {
    for (let i = 0; i < CLIENT_RETRY_ATTEMPTS; i++) {
      await new Promise((r) => setTimeout(r, CLIENT_RETRY_DELAY))
      clientlist = await sw.clients.matchAll({
        type: 'window',
        includeUncontrolled: true,
      })
      if (clientlist.length > 0) break
    }
  }

  if (clientlist.length === 0) {
    console.warn(
      '[z-torrent SW] 503 "No clients" — clientlist empty after retries, url=',
      requestUrl
    )
    return new Response('No clients', { status: 503 })
  }

  const headerRecord: Record<string, string> = {}
  request.headers.forEach((value, key) => {
    headerRecord[key] = value
  })

  const timeout = destination === 'document' ? DOCUMENT_TIMEOUT : ASSET_TIMEOUT

  const { data, port } = await requestFromWindows(
    clientlist,
    event.clientId,
    {
      url: requestUrl,
      method,
      headers: headerRecord,
      scope: sw.registration.scope,
      destination,
      type: 'z-torrent',
    },
    timeout
  )

  let timeOut: ReturnType<typeof setTimeout> | null = null
  const cleanup = (): void => {
    releasePort(port)
    if (timeOut) clearTimeout(timeOut)
  }

  const headers = normalizeSwResponseContentType(requestUrl, data.headers)
  delete headers['Transfer-Encoding']

  if (method === 'HEAD' || data.body !== 'STREAM') {
    cleanup()
    return new Response(method === 'HEAD' || data.body === false ? null : (data.body as BodyInit), {
      status: data.status,
      headers,
    })
  }

  let receivedData = false

  const stream = new ReadableStream({
    pull(controller) {
      return new Promise<void>((pullResolve) => {
        port.onmessage = ({ data: chunk }) => {
          if (timeOut) clearTimeout(timeOut)
          if (chunk) {
            receivedData = true
            controller.enqueue(chunk as Uint8Array)
          } else {
            cleanup()
            if (!receivedData) {
              controller.error(new Error('Empty stream'))
            } else {
              controller.close()
            }
          }
          pullResolve()
        }
        if (activeClients.size === 0) {
          timeOut = setTimeout(() => {
            cleanup()
            controller.error(new Error('Stream response timeout'))
            pullResolve()
          }, timeout)
        }
        port.postMessage(true)
      })
    },
    cancel() {
      cleanup()
    },
  })

  return new Response(stream, { status: data.status, headers })
}
