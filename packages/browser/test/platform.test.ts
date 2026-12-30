import { expect, test, vi } from 'vitest'

import type { File } from '@z-torrent/core'

import { BrowserServer } from '../src/lib/server.js'

test.each([
  ['audio', 'track.ogg', true],
  ['audio', 'track.OPUS', true],
  ['audio', 'track.oga', true],
  ['audio', 'track.mp3', false],
  ['video', 'movie.ogg', false],
])('range probes for %s requests to %s', (destination, name, probe) => {
  const iterator = vi.fn()
  const file = { name, [Symbol.asyncIterator]: iterator } as unknown as File
  const request = { destination, url: name, method: 'GET', headers: {} }
  BrowserServer.prototype.createFileBody(file, request, { start: 5, end: 42 })
  expect(iterator).toHaveBeenCalledWith({ start: 5, end: 42, probe })
})

test('cancelling during a pull releases the port once and leaves no keepalive', async () => {
  const server = Object.create(BrowserServer.prototype) as BrowserServer
  server.workerPortCount = 0
  server.workerKeepAliveInterval = null
  const destroy = vi.fn()
  server.onRequest = async (_req, reply): Promise<void> => {
    const body = { destroy, [Symbol.asyncIterator]: () => ({ next: async () => ({ done: true }) }) }
    reply({ status: 206, headers: {}, body })
  }
  const { port1, port2 } = new MessageChannel()
  try {
    server.wrapRequest(
      new MessageEvent('message', {
        data: { type: 'z-torrent', url: '/z-torrent/test' },
        ports: [port1],
      })
    )
    port1.onmessage!(new MessageEvent('message', { data: true }))
    port1.onmessage!(new MessageEvent('message', { data: false }))
    await Promise.resolve()
    expect(destroy).toHaveBeenCalledOnce()
    expect(server.workerPortCount).toBe(0)
    expect(server.workerKeepAliveInterval).toBeNull()
  } finally {
    port1.close()
    port2.close()
  }
})

test('browser request scheduling stays immediate even when idle callbacks are available', async () => {
  vi.stubGlobal('requestIdleCallback', vi.fn())
  try {
    const { createBrowserPlatformAdapter } = await import('../src/platform.js')
    expect(createBrowserPlatformAdapter().idleCallback).toBeNull()
  } finally {
    vi.unstubAllGlobals()
  }
})
