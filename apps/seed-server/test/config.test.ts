import { afterEach, expect, test, vi } from 'vitest'

import { loadConfig } from '../src/config.js'

const limits = {
  maxDeploySize: '10MB',
  maxTotalStorage: '1GB',
  maxDeployments: 10,
  ttl: '30d',
  rateLimit: '10/min',
}

afterEach(() => {
  vi.unstubAllEnvs()
})

test('loads a key with typed limits and defaults to private', (): void => {
  const key = { key: 'test', name: 'local', limits }
  vi.stubEnv('API_KEYS', JSON.stringify([key]))
  expect(loadConfig().apiKeys).toEqual([{ ...key, public: false }])
})

test('rejects non-numeric deployment counts', (): void => {
  vi.stubEnv(
    'API_KEYS',
    JSON.stringify([{ key: 'test', name: 'local', limits: { ...limits, maxDeployments: '10' } }])
  )
  expect(() => loadConfig()).toThrow('invalid deployment limits')
})
