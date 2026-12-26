import { expect, test } from 'vitest'

import {
  deleteDeployment,
  getActiveDeployments,
  getDeployment,
  getDeploymentsByKey,
  getStorageUsage,
  initDatabase,
  insertDeployment,
  purgeExpiredDeployments,
  updateDeploymentStatus,
} from '../src/storage/db.js'

test('SQLite preserves torrent bytes and expires deployments', () => {
  const db = initDatabase(':memory:')
  try {
    const torrent = Uint8Array.of(0, 255, 1)
    const infoHash = 'a'.repeat(40)
    expect(getDeployment(db, infoHash)).toBeNull()
    insertDeployment(db, {
      infoHash,
      apiKey: 'test',
      manifest: '{}',
      torrent,
      size: 42,
      fileCount: 1,
      ttlSeconds: null,
    })
    updateDeploymentStatus(db, infoHash, 'seeding')
    expect(getDeployment(db, infoHash)).toMatchObject({ torrent, status: 'seeding' })
    expect(getStorageUsage(db, 'test')).toBe(42)
    deleteDeployment(db, infoHash)
    expect(getActiveDeployments(db)).toHaveLength(0)
    expect(getStorageUsage(db, 'test')).toBe(0)
    db.exec("UPDATE deployments SET last_accessed_at = '2000-01-01'")
    expect(purgeExpiredDeployments(db)).toBe(1)
    expect(getDeployment(db, infoHash)).toBeNull()
  } finally {
    db.close()
  }
})

test('lists only active deployments belonging to the requested API key', (): void => {
  const db = initDatabase(':memory:')
  try {
    const deployment = {
      manifest: '{}',
      torrent: new Uint8Array([1]),
      size: 1,
      fileCount: 1,
      ttlSeconds: null,
    }
    insertDeployment(db, { ...deployment, infoHash: 'first', apiKey: 'a' })
    insertDeployment(db, { ...deployment, infoHash: 'second', apiKey: 'b' })
    insertDeployment(db, { ...deployment, infoHash: 'old', apiKey: 'a' })
    updateDeploymentStatus(db, 'old', 'expired')
    expect(getDeploymentsByKey(db, 'a').map((row) => row.info_hash)).toEqual(['first'])
    expect(getDeploymentsByKey(db, 'b').map((row) => row.info_hash)).toEqual(['second'])
    expect(getDeploymentsByKey(db, 'unknown')).toEqual([])
  } finally {
    db.close()
  }
})
