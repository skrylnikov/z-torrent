import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { expect, onTestFinished, test } from 'vitest'

import { parseTorrent } from '@z-torrent/core/parse'

import { getFiles } from '../../src/create/get-files.js'
import { createTorrentPromise, torrentFilesOf } from './helpers.js'

test('directory scans skip hidden entries, system folders and backup files', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'zt-create-'))
  onTestFinished(() => rm(dir, { recursive: true, force: true }))
  for (const folder of ['__MACOSX', '@eaDir', '.hidden', 'photos']) {
    await mkdir(join(dir, folder))
    await writeFile(join(dir, folder, 'image.jpg'), 'x')
  }
  for (const name of [
    '.env',
    'Desktop.ini',
    'Thumbs.db',
    'notes~',
    'npm-debug.log',
    'Thumbs.db.txt',
  ]) {
    await writeFile(join(dir, name), 'x')
  }
  const files = await getFiles(dir, false)
  expect(files.map((file) => file.path.join('/')).sort()).toEqual([
    'Thumbs.db.txt',
    'photos/image.jpg',
  ])
})

test('explicit files retain user dotfiles and honor filterJunkFiles', async () => {
  const names = ['.env', 'Thumbs.db', '.DS_Store', '._photo', '.notes.swp']
  for (const filterJunkFiles of [true, false]) {
    const input = names.map((name) => new File(['x'], name))
    const torrent = await createTorrentPromise(input, { name: 'files', filterJunkFiles })
    const files = torrentFilesOf(await parseTorrent(torrent))
    expect(files.map((file) => file.name).sort()).toEqual(
      filterJunkFiles ? ['.env', 'Thumbs.db'] : [...names].sort()
    )
  }
})
