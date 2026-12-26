import { expect, test, vi } from 'vitest'

test('browser request scheduling stays immediate even when idle callbacks are available', async () => {
  vi.stubGlobal('requestIdleCallback', vi.fn())
  try {
    const { createBrowserPlatformAdapter } = await import('../src/platform.js')
    expect(createBrowserPlatformAdapter().idleCallback).toBeNull()
  } finally {
    vi.unstubAllGlobals()
  }
})
