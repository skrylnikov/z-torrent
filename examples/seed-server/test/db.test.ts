import { expect, test } from 'vitest'

import {
  deleteDeployment,
  getActiveDeployments,
  getDeployment,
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
