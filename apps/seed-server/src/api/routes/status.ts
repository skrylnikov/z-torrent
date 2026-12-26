import type { DatabaseSync } from 'node:sqlite'

import type { ZTorrent } from '@z-torrent/node'
import { validateManifest, type ZTManifest } from '@z-torrent/core/manifest'

import { json } from '../http.js'
import type { ApiKeyConfig } from '../../config.js'
import { getDeployment } from '../../storage/db.js'

export function handleStatus(
  infoHash: string,
  client: ZTorrent,
  db: DatabaseSync,
  apiKey: ApiKeyConfig
): Response {
  const torrent = client.torrents.find((t) => t.infoHash === infoHash)

  if (!torrent) {
    const dep = getDeployment(db, infoHash)
    if (!dep || dep.api_key !== apiKey.key) {
      return json({ error: 'not_found', infoHash }, 404)
    }
    return json({
      infoHash,
      status: dep.status,
      ready: false,
      progress: 0,
      peers: 0,
      uploaded: dep.uploaded,
      downloaded: dep.downloaded,
      ratio: 0,
      createdAt: dep.created_at,
      lastAccessedAt: dep.last_accessed_at,
      expiresAt: dep.ttl_seconds
        ? new Date(new Date(dep.last_accessed_at).getTime() + dep.ttl_seconds * 1000).toISOString()
        : null,
    })
  }

  const dep = getDeployment(db, infoHash)
  if (!dep || dep.api_key !== apiKey.key) {
    return json({ error: 'not_found', infoHash }, 404)
  }

  let manifest: ZTManifest | null = null
  try {
    manifest = validateManifest(JSON.parse(dep.manifest))
  } catch {
    // ignore
  }

  const status = torrent.done ? 'seeding' : torrent.destroyed ? 'expired' : 'downloading'

  return json({
    infoHash: torrent.infoHash,
    status,
    ready: torrent.ready,
    progress: torrent.progress,
    peers: torrent.wires.length,
    uploaded: torrent.uploaded,
    downloaded: torrent.downloaded,
    ratio: torrent.ratio,
    createdAt: dep.created_at,
    lastAccessedAt: dep.last_accessed_at,
    expiresAt: dep.ttl_seconds
      ? new Date(new Date(dep.last_accessed_at).getTime() + dep.ttl_seconds * 1000).toISOString()
      : null,
    manifest: manifest ? { site: manifest.site, type: manifest.type } : undefined,
  })
}
