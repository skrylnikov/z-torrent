import dgram, { type Socket } from 'node:dgram'
import { createRequire } from 'node:module'
import { isIPv6, type Socket as TcpSocket } from 'node:net'

import Debug from 'debug'
import type { SocksRemoteHost, SocksProxy } from 'socks'
import { arr2hex, concat, hex2arr, randomBytes } from 'uint8-util'

import * as common from '@z-torrent/core/tracker/common'
import { Tracker, type TrackerClientContext } from '@z-torrent/core/tracker'
import { arrayRemove, compact2stringMulti, compact2stringMulti6 } from '@z-torrent/core/utils'

import { announceKey, requestAddresses } from './addresses.js'

export function urlDataOptions(url: URL): Uint8Array[] {
  const data = new TextEncoder().encode(url.pathname + url.search)
  const options: Uint8Array[] = []
  for (let i = 0; i < data.length; i += 255) {
    const chunk = data.subarray(i, i + 255)
    options.push(Uint8Array.of(2, chunk.length), chunk)
  }
  return options
}

const debug = Debug('@z-torrent/node:tracker:udp-tracker')
const requireModule = createRequire(import.meta.url)

function isSocksProxy(value: unknown): value is SocksProxy {
  return (
    typeof value === 'object' &&
    value !== null &&
    'type' in value &&
    value.type === 5 &&
    'port' in value &&
    typeof value.port === 'number' &&
    (('host' in value && typeof value.host === 'string') ||
      ('ipaddress' in value && typeof value.ipaddress === 'string'))
  )
}

interface AnnounceOpts {
  uploaded?: number
  downloaded?: number
  left?: number | string
  numwant?: number
  event?: string
  infoHash?: string | string[] | Uint8Array
  _scrape?: boolean
}

export class UDPTracker extends Tracker {
  cleanupFns: Array<() => void>
  maybeDestroyCleanup: (() => void) | null
  override DEFAULT_ANNOUNCE_INTERVAL = 30 * 60 * 1000

  constructor(client: TrackerClientContext, announceUrl: string) {
    super(client, announceUrl)
    debug('new udp tracker %s', announceUrl)

    this.cleanupFns = []
    this.maybeDestroyCleanup = null
  }

  override announce(opts: AnnounceOpts): void {
    if (this.destroyed) return
    this._request(opts)
  }

  override scrape(opts: AnnounceOpts): void {
    if (this.destroyed) return
    opts._scrape = true
    this._request(opts)
  }

  override destroy(cb?: (err?: Error | null) => void): void {
    const destroyCleanup = (): void => {
      if (timeout) {
        clearTimeout(timeout)
        timeout = null
      }
      this.maybeDestroyCleanup = null
      this.cleanupFns.slice(0).forEach((cleanup) => {
        cleanup()
      })
      this.cleanupFns = []
      cb?.()
    }

    if (this.destroyed) return cb?.()
    this.destroyed = true
    clearInterval(this.interval!)

    let timeout: NodeJS.Timeout | null

    if (this.cleanupFns.length === 0) return destroyCleanup()

    timeout = setTimeout(destroyCleanup, common.DESTROY_TIMEOUT)

    this.maybeDestroyCleanup = () => {
      if (this.cleanupFns.length === 0) destroyCleanup()
    }
  }

  _request(opts: AnnounceOpts): void {
    requestAddresses(this, !!opts._scrape, (host, _, fail) => this._sendRequest(opts, host, fail))
  }

  _sendRequest(opts: AnnounceOpts, hostname: string, fail: (err: Error) => void): void {
    const local = this.client.localAddress
    let ipv6 = isIPv6(hostname)
    const cleanup = (): void => {
      if (timeout) {
        clearTimeout(timeout)
        timeout = null
      }
      const pending = this.cleanupFns.indexOf(cleanup)
      if (pending >= 0) arrayRemove(this.cleanupFns, pending)
      if (socket) {
        socket.removeListener('error', onError)
        socket.removeListener('message', onSocketMessage)
        socket.on('error', noop)
        try {
          socket.close()
        } catch {
          // Cleanup can race with socket shutdown.
        }
        socket = null
        if (proxySocket) {
          try {
            proxySocket.destroy()
          } catch {
            // Cleanup can race with socket shutdown.
          }
          proxySocket = undefined
        }
      }
      if (this.maybeDestroyCleanup) this.maybeDestroyCleanup()
    }
    const onError = (err: Error): void => {
      cleanup()
      if (this.destroyed) return

      try {
        err.message += ` (${this.announceUrl})`
      } catch {
        // Some errors expose a read-only message.
      }
      fail(err)
    }
    const onSocketMessage = (msg: Buffer): void => {
      if (proxySocket) {
        try {
          const frame = SocksClient.parseUDPFrame(msg)
          msg = frame.data
          if (isIPv6(frame.remoteHost.host)) ipv6 = true
        } catch {
          return onError(new Error('Invalid SOCKS5 UDP frame'))
        }
      }
      const view = new DataView(transactionId.buffer)
      if (msg.length < 8 || msg.readUInt32BE(4) !== view.getUint32(0)) {
        return onError(new Error('tracker sent invalid transaction id'))
      }

      const action = msg.readUInt32BE(0)
      debug('UDP response %s, action %s', this.announceUrl, action)
      switch (action) {
        case 0: {
          if (msg.length < 16) return onError(new Error('invalid udp handshake'))

          if (opts!._scrape) scrape(msg.slice(8, 16) as Uint8Array)
          else announce(msg.slice(8, 16) as Uint8Array, opts!)

          break
        }
        case 1: {
          if (msg.length < 20 || (msg.length - 20) % (ipv6 ? 18 : 6) !== 0)
            return onError(new Error('invalid announce message'))
          cleanup()
          if (this.destroyed) return

          const interval = msg.readUInt32BE(8)
          if (interval) {
            this.setInterval(interval * 1000)
            this.client.emit('update', {
              announce: this.announceUrl,
              complete: msg.readUInt32BE(16),
              incomplete: msg.readUInt32BE(12),
            })
          }

          let addrs: string[]
          try {
            addrs = (ipv6 ? compact2stringMulti6 : compact2stringMulti)(msg.subarray(20))
          } catch (err) {
            this.client.emit('warning', err)
            return
          }
          addrs.forEach((addr) => {
            this.client.emit('peer', addr)
          })

          break
        }
        case 2: {
          cleanup()
          if (this.destroyed) return

          if (msg.length < 20 || (msg.length - 8) % 12 !== 0) {
            return onError(new Error('invalid scrape message'))
          }
          if ((msg.length - 8) / 12 !== infoHashes.length) {
            return onError(new Error('unexpected scrape result count'))
          }

          for (let i = 0, len = (msg.length - 8) / 12; i < len; i += 1) {
            this.client.emit('scrape', {
              announce: this.announceUrl,
              infoHash: infoHashes[i],
              complete: msg.readUInt32BE(8 + i * 12),
              downloaded: msg.readUInt32BE(12 + i * 12),
              incomplete: msg.readUInt32BE(16 + i * 12),
            })
          }

          break
        }
        case 3:
          return onError(new Error(msg.subarray(8).toString() || 'invalid error message'))
        default:
          onError(new Error('tracker sent invalid action'))
          break
      }
    }
    const announce = (connectionId: Uint8Array, opts: AnnounceOpts): void => {
      transactionId = genTransactionId()

      send(
        concat([
          connectionId,
          common.toUInt32(common.ACTIONS.ANNOUNCE),
          transactionId,
          this.client.infoHashBuffer,
          this.client.peerIdBuffer,
          toUInt64(opts.downloaded || 0),
          opts.left != null ? toUInt64(opts.left) : hex2arr('ffffffffffffffff'),
          toUInt64(opts.uploaded || 0),
          common.toUInt32(
            opts.event && opts.event !== 'paused' && Object.hasOwn(common.EVENTS, opts.event)
              ? common.EVENTS[opts.event as keyof typeof common.EVENTS]
              : 0
          ),
          common.toUInt32(0),
          common.toUInt32(announceKey(this.client)),
          common.toUInt32(opts.numwant || 0),
          toUInt16(this.client.port),
          ...urlDataOptions(new URL(this.announceUrl)),
        ]),
        relay
      )
    }

    if (!opts) opts = {}

    const { port: parsedPort } = common.parseUrl(this.announceUrl)
    const port = parsedPort || '80'

    const requested = opts.infoHash
    const infoHashes =
      Array.isArray(requested) && requested.length
        ? requested
        : [
            requested instanceof Uint8Array
              ? arr2hex(requested)
              : typeof requested === 'string' && requested
                ? requested
                : this.client.infoHash,
          ]
    let timeout: NodeJS.Timeout | null
    let proxySocket: TcpSocket | undefined
    let socket: Socket | null
    let relay: SocksRemoteHost | undefined
    let SocksClient: typeof import('socks').SocksClient

    let transactionId = genTransactionId()

    this.cleanupFns.push(cleanup)
    const config = this.client.proxyOpts?.socksProxy
    if (config) {
      if (typeof config !== 'object' || !('proxy' in config) || !isSocksProxy(config.proxy)) {
        return onError(new Error('UDP tracking requires a SOCKS5 proxy'))
      }
      try {
        SocksClient = (requireModule('socks') as typeof import('socks')).SocksClient
        const client = new SocksClient({
          command: 'associate',
          proxy: config.proxy,
          destination: { host: '0.0.0.0', port: 0 },
          timeout: common.REQUEST_TIMEOUT,
        })
        client.on('error', onError)
        client.on('established', ({ socket: control, remoteHost }) => {
          if (!this.cleanupFns.includes(cleanup)) {
            control.destroy()
            return
          }
          if (!remoteHost) {
            control.destroy()
            return onError(new Error('Missing SOCKS5 relay address'))
          }
          proxySocket = control
          relay = remoteHost
          onGotConnection()
        })
        client.connect()
      } catch (err) {
        const cause = err instanceof Error ? err : new Error(String(err))
        const error =
          (cause as NodeJS.ErrnoException).code === 'MODULE_NOT_FOUND'
            ? new Error('Install socks@^2.8.7 to use SOCKS5 with UDP trackers', { cause })
            : cause
        queueMicrotask(() => onError(error))
      }
    } else {
      onGotConnection()
    }

    function onGotConnection(): void {
      socket = dgram.createSocket(isIPv6(relay?.host ?? hostname) ? 'udp6' : 'udp4')
      socket.once('error', onError)
      socket.on('message', onSocketMessage)
      if (!relay && local && local !== '::') socket.bind(0, local)
      timeout = setTimeout(() => {
        if (opts!.event === 'stopped') cleanup()
        else onError(new Error(`tracker request timed out (${opts!.event})`))
        timeout = null
      }, common.REQUEST_TIMEOUT)
      if (timeout.unref) timeout.unref()

      send(
        concat([common.CONNECTION_ID, common.toUInt32(common.ACTIONS.CONNECT), transactionId]),
        relay
      )
    }

    function send(message: Uint8Array, proxyInfo?: SocksRemoteHost) {
      if (proxyInfo) {
        const pack = SocksClient.createUDPFrame({
          remoteHost: { host: hostname, port: parseInt(port) },
          data: Buffer.from(message),
        })
        socket!.send(pack, 0, pack.length, proxyInfo.port, proxyInfo.host)
      } else {
        socket!.send(message, 0, message.length, parseInt(port), hostname)
      }
    }

    function scrape(connectionId: Uint8Array) {
      transactionId = genTransactionId()

      const infoHash = concat(infoHashes.map((hash) => hex2arr(hash)))

      send(
        concat([connectionId, common.toUInt32(common.ACTIONS.SCRAPE), transactionId, infoHash]),
        relay
      )
    }
  }
}

function genTransactionId(): Uint8Array {
  return randomBytes(4)
}

function toUInt16(n: number): Uint8Array {
  const buf = new Uint8Array(2)
  const view = new DataView(buf.buffer)
  view.setUint16(0, n)
  return buf
}

const MAX_UINT = 4294967295

function toUInt64(n: number | string): Uint8Array {
  if (typeof n === 'string') {
    n = parseInt(n)
  }
  if (n > MAX_UINT) {
    const buf = new Uint8Array(8)
    const view = new DataView(buf.buffer)
    view.setBigUint64(0, BigInt(n))
    return buf
  }
  return concat([new Uint8Array(4), common.toUInt32(n)])
}

function noop() {}
