import { randomBytes } from 'node:crypto'
import { lookup } from 'node:dns'
import { isIP } from 'node:net'

import type { Tracker, TrackerClientContext } from '@z-torrent/core/tracker'
import { parseUrl, REQUEST_TIMEOUT } from '@z-torrent/core/tracker/common'

const keys = new WeakMap<TrackerClientContext, number>()

/** BEP 7 uses the same opaque key on both networks for this torrent session. */
export function announceKey(client: TrackerClientContext): number {
  let key = keys.get(client)
  if (key === undefined) {
    key = randomBytes(4).readUInt32BE()
    keys.set(client, key)
  }
  return key
}

type Request = (address: string, pin: boolean, fail: (err: Error) => void) => void

/** Use one OS-selected source per family. Never resolve a proxy's destination locally. */
export function requestAddresses(
  tracker: Tracker & { cleanupFns: Array<() => void>; maybeDestroyCleanup: (() => void) | null },
  scrape: boolean,
  request: Request
): void {
  const host = parseUrl(tracker.announceUrl).hostname.replace(/^\[|\]$/g, '')
  let remaining = 1
  const fail = (error: Error): void => {
    if (--remaining !== 0 || tracker.destroyed) return
    tracker.client.emit('trackerError', error)
    tracker.client.emit('warning', error)
  }
  const http = !tracker.announceUrl.startsWith('udp:')
  if (
    tracker.client.proxyOpts?.socksProxy ||
    (http &&
      (tracker.client.proxyOpts ||
        process.env['NODE_USE_ENV_PROXY'] === '1' ||
        process.execArgv.includes('--use-env-proxy')))
  )
    return request(host, false, fail)
  const local = tracker.client.localAddress
  const family = local && local !== '::' ? isIP(local) : 0
  if (isIP(host)) {
    if (family && family !== isIP(host))
      return queueMicrotask(() => fail(new Error('Tracker address family does not match listener')))
    return request(host, !!family, fail)
  }

  const cleanup = (): void => {
    clearTimeout(timer)
    const index = tracker.cleanupFns.indexOf(cleanup)
    if (index >= 0) tracker.cleanupFns.splice(index, 1)
    tracker.maybeDestroyCleanup?.()
  }
  const timer = setTimeout(() => {
    cleanup()
    fail(new Error('Tracker DNS lookup timed out'))
  }, REQUEST_TIMEOUT)
  timer.unref()
  tracker.cleanupFns.push(cleanup)
  lookup(host, { all: true, family }, (err, addresses) => {
    if (!tracker.cleanupFns.includes(cleanup)) return
    if (err || !addresses.length) {
      cleanup()
      return fail(err ?? new Error('No tracker addresses'))
    }
    const v4 = addresses.find((a) => a.family === 4)
    const v6 = addresses.find((a) => a.family === 6)
    if (v4 && v6 && !scrape) {
      remaining = 2
      request(v4.address, true, fail)
      request(v6.address, true, fail)
    } else {
      request((v4 ?? v6)!.address, !!family, fail)
    }
    cleanup()
  })
}
