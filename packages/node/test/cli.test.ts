import { execFileSync, spawnSync } from 'node:child_process'
import { join } from 'node:path'

import { expect, test } from 'vitest'

import { parseTorrent } from '@z-torrent/core/parse'
import { fixtures } from '@z-torrent/fixtures'

const create = join(import.meta.dirname, '../dist/bin/create.js')
const tracker = join(import.meta.dirname, '../dist/bin/tracker.js')

test.each(['v1', 'v2', 'hybrid'])(
  'create-torrent preserves %s names, repeated URLs and typed metadata',
  async (version) => {
    const torrent = execFileSync(process.execPath, [
      create,
      fixtures.leaves.contentPath!,
      '-n',
      '007',
      '--protocolVersion',
      version,
      '--private',
      'true',
      '--pieceLength=32768',
      '--creationDate',
      '1700000000000',
      '--announce',
      'https://a.test/',
      '--announce=https://b.test/',
      '--urlList',
      'https://c.test/',
      '--urlList=https://d.test/',
    ])
    const meta = await parseTorrent(torrent)
    expect(meta.version).toBe(version)
    expect(meta.files?.[0]?.path).toBe('007')
    expect(meta.name).toBe('007')
    expect(meta.private).toBe(true)
    expect(meta.pieceLength).toBe(32768)
    expect(meta.created?.getTime()).toBe(1700000000000)
    expect(meta.announce).toEqual(['https://a.test/', 'https://b.test/'])
    expect(meta.urlList).toEqual(['https://c.test/', 'https://d.test/'])
  }
)

test('built tracker accepts both boolean forms and rejects an out-of-range port', () => {
  for (const flag of ['--stats=false', '--no-stats']) {
    const help = execFileSync(process.execPath, [tracker, flag, '-h'], { encoding: 'utf8' })
    expect(help).toContain('--port')
  }
  const invalid = spawnSync(process.execPath, [tracker, '-p', '65536'], {
    encoding: 'utf8',
    timeout: 3000,
  })
  expect(invalid.status).toBe(1)
  expect(invalid.stderr).toContain('Invalid --port')
})
