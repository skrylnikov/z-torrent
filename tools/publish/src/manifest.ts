import fs from 'fs'
import path from 'path'
import { createRequire } from 'module'

import { validateManifest, type ZTManifest } from '@z-torrent/core/manifest'

import type { PublishConfig } from './types.js'

const require = createRequire(import.meta.url)
let publisherVersion = '0.0.1'
try {
  const pkg: unknown = require('../package.json')
  if (pkg && typeof pkg === 'object' && 'version' in pkg && typeof pkg.version === 'string')
    publisherVersion = pkg.version
} catch {
  // Keep the fallback version when running without package metadata.
}

export function buildManifest(
  config: PublishConfig,
  meta: { totalSize: number; fileCount: number }
): ZTManifest {
  const manifest: ZTManifest = {
    version: 1,
    site: { ...config.site },
    type: config.type,
  }

  if (config.routing) manifest.routing = { ...config.routing }
  if (config.priority) manifest.priority = [...config.priority]
  if (config.framework) manifest.framework = config.framework
  if (config.buildTool) manifest.buildTool = config.buildTool

  manifest._meta = {
    publishedAt: new Date().toISOString(),
    publisherVersion,
    totalSize: meta.totalSize,
    fileCount: meta.fileCount,
  }

  return validateManifest(manifest)
}

export function validateEntryFile(dir: string, manifest: ZTManifest): void {
  const entry = manifest.routing?.entry ?? 'index.html'
  let root: string
  try {
    root = fs.realpathSync(path.resolve(dir))
  } catch {
    throw new Error(`Publish directory unreadable: ${dir}`)
  }
  const entryPath = path.resolve(root, entry)
  const rel = path.relative(root, entryPath)
  if (rel.startsWith('..') || path.isAbsolute(rel)) {
    throw new Error(`Entry path escapes publish directory: ${entry}`)
  }
  if (!fs.existsSync(entryPath)) {
    throw new Error(`Entry file not found: ${entryPath}`)
  }
  const st = fs.statSync(entryPath)
  if (!st.isFile()) {
    throw new Error(`Entry must be a file: ${entry}`)
  }
}
