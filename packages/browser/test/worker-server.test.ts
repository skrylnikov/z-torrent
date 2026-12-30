/// <reference lib="webworker" />
import { afterEach, beforeEach, expect, test, vi } from 'vitest'

import { BrowserServer } from '../src/lib/server.js'

const url = 'https://test.local/z-torrent/' + 'a'.repeat(40) + '/track.ogg'
const match = vi.fn<Cache['match']>()
const put = vi.fn<Cache['put']>()
const windows: ReturnType<typeof tab>[] = []
let handleFetch: typeof import('../src/lib/worker-server.js').handleFetch

function tab(
  id: string,
  present = true
): { id: string; server: BrowserServer; postMessage: ReturnType<typeof vi.fn> } {
  const file = {
    name: 'track.ogg',
    path: 'track.ogg',
    type: 'audio/ogg',
    length: 8,
    async *[Symbol.asyncIterator]({ start = 0, end = 7 } = {}): AsyncGenerator<Uint8Array> {
      yield new TextEncoder().encode('abcdefgh'.slice(start, end + 1))
    },
  }
  const server = Object.assign(Object.create(BrowserServer.prototype) as BrowserServer, {
    client: { ready: true, get: async () => (present ? { files: [file] } : null) },
    opts: {},
    pathname: '/z-torrent',
    workerPortCount: 0,
    workerKeepAliveInterval: null,
  })
  const postMessage = vi.fn((data: unknown, ports: MessagePort[]) => {
    server.wrapRequest(new MessageEvent('message', { data, ports }))
  })
  return { id, server, postMessage }
}

async function request(init: RequestInit, clientId = ''): Promise<Response> {
  const response = await handleFetch({
    request: new Request(url, init),
    clientId,
    waitUntil: vi.fn(),
  } as unknown as FetchEvent)
  if (!response) throw new Error('Request was not routed to the worker')
  return response
}

beforeEach(async () => {
  vi.stubGlobal('self', {
    registration: { scope: 'https://test.local/' },
    addEventListener: vi.fn(),
    clients: { matchAll: async () => windows },
  })
  vi.stubGlobal('caches', { open: async () => ({ match, put }) })
  vi.resetModules()
  handleFetch = (await import('../src/lib/worker-server.js')).handleFetch
})

afterEach(async () => {
  await vi.waitFor(() => {
    for (const { server } of windows) expect(server.workerPortCount).toBe(0)
  })
  windows.length = 0
  vi.unstubAllGlobals()
  vi.resetAllMocks()
})

test('HEAD and Range bypass cached full files and no-store streams are not cached', async () => {
  windows.push(tab('owner'))
  match.mockResolvedValue(new Response('abcdefgh'))
  const head = await request({ method: 'HEAD' })
  expect(head.body).toBeNull()
  expect(head.headers.get('Content-Length')).toBe('8')
  const range = await request({ headers: { Range: 'bytes=3-5' } })
  expect(range.status).toBe(206)
  expect(await range.text()).toBe('def')
  expect(match).not.toHaveBeenCalled()
  match.mockResolvedValue(undefined)
  expect(await (await request({})).text()).toBe('abcdefgh')
  expect(put).not.toHaveBeenCalled()
})

test('the initiating tab can answer without opening other streams', async () => {
  const other = tab('other')
  windows.push(other, tab('owner'))
  expect(await (await request({}, 'owner')).text()).toBe('abcdefgh')
  expect(other.postMessage).not.toHaveBeenCalled()
})

test('a missing file in one tab does not mask another tab and losing streams close', async () => {
  windows.push(tab('missing', false), tab('owner'), tab('copy'))
  const response = await request({ headers: { Range: 'bytes=2-4' } }, 'missing')
  expect(response.status).toBe(206)
  expect(await response.text()).toBe('cde')
})

test('all missing replies produce a 404 and release every port', async () => {
  windows.push(tab('one', false), tab('two', false))
  expect((await request({})).status).toBe(404)
})

test('a tab without a listener does not block fallback', async () => {
  const silent = tab('silent')
  silent.postMessage.mockImplementation(() => {})
  windows.push(silent, tab('other'))
  const response = await request({}, 'silent')
  expect(await response.text()).toBe('abcdefgh')
})
