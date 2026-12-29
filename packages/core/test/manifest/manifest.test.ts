import { expect, test } from 'vitest'

import { validateManifest, ztManifestSchema } from '@z-torrent/core/manifest'
import * as manifest from '@z-torrent/manifest'

const base = { version: 1, site: { name: 'Demo' } }

test('both public entries share the schema, parsed output and validation errors', () => {
  expect(ztManifestSchema).toBe(manifest.ztManifestSchema)
  expect(validateManifest).toBe(manifest.validateManifest)
  expect(validateManifest({ ...base, type: 'spa', extra: true })).toEqual({ ...base, type: 'spa' })
  const result = ztManifestSchema.safeParse({ ...base, type: 'spa', site: { name: '' } })
  expect(result.success).toBe(false)
  if (!result.success) {
    expect(result.error.name).toBe('ZodError')
    expect(result.error.issues[0]?.path).toEqual(['site', 'name'])
  }
})

test.each(['static', 'spa'])('accepts a %s site', (type: string): void => {
  expect(validateManifest({ ...base, type })).toEqual({ ...base, type })
})

test.each([
  base,
  { ...base, type: 'unknown' },
  { ...base, type: 'spa', routing: { redirects: [{ from: '/', to: '/index', status: 200 }] } },
])('rejects invalid manifest %j', (value: unknown): void => {
  expect(() => validateManifest(value)).toThrow()
})
