import { fixtures } from '@z-torrent/fixtures'
import bencode from 'bencode'
import Protocol from '@z-torrent/core/protocol'
import { expect, test } from 'vitest'
import { hash } from 'uint8-util'
import { createUtMetadata, UtMetadata } from '@z-torrent/core/ut-metadata'

const { leavesMetadata } = fixtures

test('wire.use(createUtMetadata())', () => {
  const wire = new Protocol()
  wire.pipe(wire)

  wire.use(createUtMetadata())

  const utMetadata = wire['ut_metadata'] as UtMetadata
  expect(utMetadata).toBeTruthy()
  expect(typeof utMetadata.fetch).toBe('function')
  expect(typeof utMetadata.cancel).toBe('function')
  expect(utMetadata.metadata).toBeFalsy()
})

test('wire.use(createUtMetadata(metadata))', async () => {
  const wire = new Protocol()
  wire.pipe(wire)

  wire.use(createUtMetadata(leavesMetadata.torrent))

  const utMetadata = wire['ut_metadata'] as UtMetadata
  expect(utMetadata).toBeTruthy()
  expect(typeof utMetadata.fetch).toBe('function')
  expect(typeof utMetadata.cancel).toBe('function')

  await new Promise<void>((r) => queueMicrotask(r))

  const info = bencode.decode(leavesMetadata.torrent!) as { info: unknown }
  const encodedInfo = Uint8Array.from(bencode.encode(info.info))
  expect(utMetadata.metadata).toEqual(encodedInfo)
})

test('setMetadata v2-only: handshake info_hash is truncated SHA-256, not SHA-1', async () => {
  const wire = { extended: () => {}, extendedHandshake: {} }
  const info = bencode.decode(leavesMetadata.torrent!) as { info: unknown }
  const encodedInfo = Uint8Array.from(bencode.encode(info.info))
  const sha256Hex = (await hash(encodedInfo, 'hex', 'sha-256')).toLowerCase()
  const truncatedHandshake = sha256Hex.slice(0, 40)

  const ut = new UtMetadata(wire, undefined, sha256Hex)
  ut.onHandshake(truncatedHandshake, '', {})
  expect(await ut.setMetadata(encodedInfo)).toBe(true)
})

test('setMetadata hybrid: verify both SHA-256(info) and SHA-1(info)', async () => {
  const wire = { extended: () => {}, extendedHandshake: {} }
  const info = bencode.decode(leavesMetadata.torrent!) as { info: unknown }
  const encodedInfo = Uint8Array.from(bencode.encode(info.info))
  const sha256Hex = (await hash(encodedInfo, 'hex', 'sha-256')).toLowerCase()
  const sha1Hex = (await hash(encodedInfo, 'hex')).toLowerCase()

  const ut = new UtMetadata(wire, undefined, sha256Hex)
  ut.onHandshake(sha1Hex, '', {})
  expect(await ut.setMetadata(encodedInfo)).toBe(true)
})
