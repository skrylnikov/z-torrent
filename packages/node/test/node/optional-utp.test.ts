import { registerHooks } from 'node:module'

import { expect, test, vi } from 'vitest'

import { LOCAL_CLIENT_OPTIONS } from '../common.js'

test('without utp-native TCP listens silently unless uTP is explicitly requested', async () => {
  const hooks = registerHooks({
    resolve(specifier, context, next) {
      if (specifier === 'utp-native') {
        throw Object.assign(new Error('Missing utp-native'), { code: 'MODULE_NOT_FOUND' })
      }
      return next(specifier, context)
    },
  })
  const log = vi.spyOn(console, 'warn')
  try {
    const { ZTorrent } = await import('../../dist/index.js')
    expect(ZTorrent.UTP_SUPPORT).toBe(false)
    for (const opts of [{}, { utp: true }]) {
      const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, ...opts, tcpHost: '127.0.0.1' })
      const warning = vi.fn<(error: Error) => void>()
      client.on('warning', warning)
      try {
        await new Promise<void>((resolve, reject) => {
          client.once('error', reject)
          client.once('listening', resolve)
        })
        expect(client.utp).toBe(false)
        expect(client.torrentPort).toBeGreaterThan(0)
        expect(warning).toHaveBeenCalledTimes(opts.utp ? 1 : 0)
        if (opts.utp) expect(warning.mock.calls[0]![0].message).toContain('utp-native')
      } finally {
        await new Promise<void>((resolve) => client.destroy(() => resolve()))
      }
    }
    expect(log).not.toHaveBeenCalled()
  } finally {
    log.mockRestore()
    hooks.deregister()
  }
})
