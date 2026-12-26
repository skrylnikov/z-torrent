import assert from 'assert'
import os from 'os'
import fs from 'fs'
import path from 'path'

export const LOCAL_CLIENT_OPTIONS = {
  dht: false,
  lsd: false,
  tracker: false,
  natUpnp: false,
  natPmp: false,
} as const

/**
 * `pnpm test` (default): только быстрые тесты без хрупкой UDP/DHT/трекер-сокетной математики.
 * `Z_TORRENT_LIVE=1 pnpm run test-live` — полный набор localhost-интеграции.
 */
export const LIVE_NETWORK = process.env['Z_TORRENT_LIVE'] === '1'

/** Обычный `pnpm test`: seed/hash крупных фикстур, duplicate, bitfield и т.д. */
export const SEED_HEAVY_TIMEOUT_MS = 5_000

/** `Z_TORRENT_LIVE=1`: трекер, DHT-файл, blocklist, addPeer, seed-stream, file.select+idle. */
export const LIVE_TEST_TIMEOUT_MS = 15_000

/** Два клиента на localhost (deselect, select и т.п.). */
export const PEER_LOCAL_TIMEOUT_MS = 15_000

/** Remove optional BEP 46 / v2 `xt=urn:btmh:…` segment for stable magnet comparisons. */
export function stripMagnetV2Xt(uri: string): string {
  return uri.replace(/&xt=urn%3Abtmh%3A[^&]*/gi, '').replace(/&xt=urn:btmh:[^&]*/gi, '')
}

export function expectSameMagnet(actual: string, expected: string): void {
  assert.strictEqual(stripMagnetV2Xt(actual), stripMagnetV2Xt(expected))
}

export function getDownloadPath(infix: string, infoHash: string): string {
  let tmpPath: string
  try {
    tmpPath = path.join(fs.statSync('/tmp') && '/tmp')
  } catch {
    tmpPath = path.join(typeof os.tmpdir === 'function' ? os.tmpdir() : '/')
  }
  return path.join(tmpPath, 'z-torrent', 'test', infix, infoHash)
}

export function listeningPort(
  server: { address(): string | { port: number } | null } | null
): number {
  const address = server?.address()
  if (!address || typeof address === 'string')
    throw new Error('Expected a listening network server')
  return address.port
}

interface EventSource {
  once(event: string, handler: (...args: unknown[]) => void): unknown
  off(event: string, handler: (...args: unknown[]) => void): unknown
}
export function waitForEvent(source: EventSource, event: string): Promise<unknown[]> {
  return new Promise((resolve, reject) => {
    const onError = (error: unknown): void => {
      source.off(event, onEvent)
      reject(error)
    }
    const onEvent = (...args: unknown[]): void => {
      source.off('error', onError)
      resolve(args)
    }
    source.once('error', onError)
    source.once(event, onEvent)
  })
}
