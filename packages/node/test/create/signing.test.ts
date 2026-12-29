import { execFileSync, spawnSync } from 'node:child_process'
import { verify, X509Certificate } from 'node:crypto'
import { link, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { expect, onTestFinished, test } from 'vitest'

import { parseTorrentSync, toTorrentFile } from '@z-torrent/core/parse'

import { createTorrentPromise } from './helpers.js'

const create = join(import.meta.dirname, '../../dist/bin/create.js')

test('BEP 35 signs the final info dictionary and survives metainfo export', async () => {
  const dir = await mkdtemp(join(tmpdir(), 'zt-sign-'))
  onTestFinished(() => rm(dir, { recursive: true, force: true }))
  const key = join(dir, 'key.pem')
  const cert = join(dir, 'cert.pem')
  const payload = join(dir, 'data')
  await mkdir(payload)
  await writeFile(join(payload, 'sample.txt'), 'test')
  execFileSync(
    'openssl',
    [
      'req',
      '-x509',
      '-newkey',
      'rsa:2048',
      '-nodes',
      '-days',
      '1',
      '-subj',
      '/CN=org.example',
      '-keyout',
      key,
      '-out',
      cert,
    ],
    { stdio: 'ignore' }
  )
  const identity = new X509Certificate(await readFile(cert))
  const flags = ['--signer', 'org.example', '--signCert', cert, '--signKey', key]
  const update = 'https://example.org/latest?series=1'
  for (const version of ['v1', 'hybrid', 'v2']) {
    const raw = execFileSync(process.execPath, [
      create,
      payload,
      ...flags,
      '--protocolVersion',
      version,
      ...(version === 'v2' ? [] : ['--updateUrl', update]),
    ])
    const parsed = parseTorrentSync(raw)
    expect(parsed.version).toBe(version)
    expect(raw.includes('PRIVATE KEY')).toBe(false)
    for (const meta of [parsed, parseTorrentSync(toTorrentFile(parsed))]) {
      const record = meta.signatures?.['org.example']
      expect(meta.info?.originator).toEqual(new Uint8Array(identity.raw))
      expect(record?.certificate).toEqual(meta.info?.originator)
      expect(verify('sha256', meta.infoBuffer!, identity.publicKey, record!.signature)).toBe(true)
      if (version !== 'v2') expect(new TextDecoder().decode(meta.info?.['update-url'])).toBe(update)
    }
  }
  const signing = { id: 'org.example', certificatePath: cert, privateKeyPath: key }
  await expect(
    createTorrentPromise(payload, {
      signing: { ...signing, updateUrl: 'https://example.org/?info_hash=x' },
    })
  ).rejects.toThrow('update URL')
  const overwrite = spawnSync(process.execPath, [create, payload, ...flags, '-o', key])
  expect(overwrite.status).not.toBe(0)
  expect(overwrite.stderr.toString()).toContain('overwrite publisher')
  await link(key, join(payload, 'alias'))
  await expect(createTorrentPromise(payload, { signing })).rejects.toThrow('outside the torrent')
})
