import { Agent, get as httpGet, type IncomingMessage } from 'node:http'
import { get as httpsGet } from 'node:https'
import { isIP } from 'node:net'
import { buffer } from 'node:stream/consumers'

import bencode from 'bencode'
import Debug from 'debug'
import { bin2hex, hex2bin, arr2text, text2arr, arr2hex } from 'uint8-util'

import {
  arrayRemove,
  unpackIp,
  compact2stringMulti,
  compact2stringMulti6,
} from '@z-torrent/core/utils'
import * as common from '@z-torrent/core/tracker/common'
import { Tracker, type TrackerClientContext } from '@z-torrent/core/tracker'

import { announceKey, requestAddresses } from './addresses.js'

const debug = Debug('@z-torrent/node:tracker:http-tracker')
const HTTP_SCRAPE_SUPPORT = /\/(announce)[^/]*$/

interface AnnounceOpts {
  uploaded?: number
  downloaded?: number
  left?: number
  numwant?: number
  compact?: number
  event?: string
}

interface ScrapeOpts {
  infoHash?: string | string[]
}

interface ScrapeStats {
  complete: number
  incomplete: number
  downloaded?: number
}

interface BencodeResponse {
  interval?: number
  'min interval'?: number
  'tracker id'?: string | Uint8Array
  info_hash?: string | Uint8Array
  peers?: Uint8Array | Array<{ ip: string | Uint8Array; port: number }>
  peers6?: Uint8Array | Array<{ ip: string | Uint8Array; port: number }>
  'failure reason'?: string | Uint8Array
  'warning message'?: string | Uint8Array
  files?: Record<string, ScrapeStats>
  host?: Record<string, ScrapeStats>
  [key: string]: unknown
}

function trackerMessage(value?: string | Uint8Array): string | undefined {
  return typeof value === 'string' || value === undefined ? value : arr2text(value)
}

function abortTimeout(ms: number): AbortController {
  const controller = new AbortController()
  const timeout = setTimeout(() => {
    controller.abort()
  }, ms)
  controller.signal.addEventListener('abort', () => clearTimeout(timeout), { once: true })
  if (timeout.unref) timeout.unref()
  return controller
}

export class HTTPTracker extends Tracker {
  scrapeUrl: string | null
  cleanupFns: Array<() => void>
  maybeDestroyCleanup: (() => void) | null
  _trackerId?: string
  private readonly _retryAt = new Map<string, number>()
  override DEFAULT_ANNOUNCE_INTERVAL = 30 * 60 * 1000

  constructor(client: TrackerClientContext, announceUrl: string) {
    super(client, announceUrl)

    debug('new http tracker %s', announceUrl)

    this.scrapeUrl = null

    const match = this.announceUrl.match(HTTP_SCRAPE_SUPPORT)
    if (match) {
      const pre = this.announceUrl.slice(0, match.index)
      const post = this.announceUrl.slice(match.index! + 9)
      this.scrapeUrl = `${pre}/scrape${post}`
    }

    this.cleanupFns = []
    this.maybeDestroyCleanup = null
  }

  override announce(opts: AnnounceOpts): void {
    if (this.destroyed) return

    const params = {
      key: announceKey(this.client),
      ...opts,
      ...(this._trackerId ? { trackerid: this._trackerId } : {}),
      compact: opts.compact == null ? 1 : opts.compact,
      info_hash: this.client.infoHashBinary,
      peer_id: this.client.peerIdBinary,
      port: this.client.port,
    }

    if (params.left !== 0 && !params.left) params.left = 16384

    requestAddresses(this, false, (address, pin, fail) => {
      this._request(this.announceUrl, params, pin ? address : undefined)
        .then((data) => {
          if (data && !this.destroyed) this._onAnnounceResponse(data)
        })
        .catch((cause: unknown) => fail(cause instanceof Error ? cause : new Error(String(cause))))
    })
  }

  override scrape(opts: ScrapeOpts): void {
    if (this.destroyed) return

    if (!this.scrapeUrl) {
      this.client.emit('error', new Error(`scrape not supported ${this.announceUrl}`))
      return
    }

    const infoHashes =
      Array.isArray(opts.infoHash) && opts.infoHash.length > 0
        ? opts.infoHash.map((infoHash) => hex2bin(infoHash))
        : (opts.infoHash && hex2bin(opts.infoHash as string)) || this.client.infoHashBinary
    const params = {
      info_hash: infoHashes,
    }
    this._request(this.scrapeUrl, params)
      .then((data) => {
        if (data && !this.destroyed) this._onScrapeResponse(data)
      })
      .catch((cause: unknown) => {
        if (!this.destroyed)
          this.client.emit('warning', cause instanceof Error ? cause : new Error(String(cause)))
      })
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

  async _request(
    requestUrl: string,
    params: Parameters<typeof common.querystringStringify>[0],
    address?: string
  ): Promise<BencodeResponse | undefined> {
    const parsedUrl = new URL(
      requestUrl +
        (requestUrl.indexOf('?') === -1 ? '?' : '&') +
        common.querystringStringify(params)
    )
    const announce = requestUrl === this.announceUrl
    const key = announce ? 'announce' : parsedUrl.search
    const retryAt = this._retryAt.get(key)
    if (retryAt !== undefined) {
      if (Date.now() < retryAt) throw new Error('Request deferred by tracker retry policy')
      this._retryAt.delete(key)
    }
    let agent: unknown
    if (this.client.proxyOpts) {
      agent =
        parsedUrl.protocol === 'https:'
          ? this.client.proxyOpts.httpsAgent
          : this.client.proxyOpts.httpAgent
      if (!agent && this.client.proxyOpts.socksProxy) {
        agent = this.client.proxyOpts.socksProxy
      }
    }

    const controller = abortTimeout(common.REQUEST_TIMEOUT)
    const cleanup = (): void => {
      const index = this.cleanupFns.indexOf(cleanup)
      if (index < 0) return
      arrayRemove(this.cleanupFns, index)
      controller.abort()
      this.maybeDestroyCleanup?.()
    }

    this.cleanupFns.push(cleanup)

    let status: number | undefined
    let data: Uint8Array
    const signal = controller.signal
    const headers = { 'user-agent': this.client.userAgent || '' }
    try {
      if (address || agent instanceof Agent) {
        const get = parsedUrl.protocol === 'https:' ? httpsGet : httpGet
        const response = await new Promise<IncomingMessage>((resolve, reject) => {
          // Keep the hostname for Host and TLS while pinning this connection to its family.
          get(
            parsedUrl,
            {
              signal,
              headers,
              ...(address
                ? {
                    agent: false,
                    localAddress:
                      this.client.localAddress === '::' ? undefined : this.client.localAddress,
                    family: isIP(address),
                    lookup: (_host, _opts, done) => done(null, address, isIP(address)),
                  }
                : { agent: agent as Agent }),
            },
            resolve
          ).once('error', reject)
        })
        status = response.statusCode
        const location = response.headers.location
        if (
          address &&
          location &&
          status &&
          [301, 302, 303, 307, 308].includes(status) &&
          !this.client.localAddress
        ) {
          response.resume()
          const redirected = await globalThis.fetch(new URL(location, parsedUrl), {
            signal,
            headers,
          })
          status = redirected.status
          data = new Uint8Array(await redirected.arrayBuffer())
        } else {
          data = await buffer(response)
        }
      } else {
        const init: RequestInit & { dispatcher?: unknown } = { signal, headers }
        if (agent) init.dispatcher = agent
        const response = await globalThis.fetch(parsedUrl, init)
        status = response.status
        data = new Uint8Array(await response.arrayBuffer())
      }
    } finally {
      cleanup()
    }
    if (this.destroyed) return

    const httpError =
      status === 200 ? null : new Error(`Non-200 response code ${status} from ${this.announceUrl}`)
    if (!data || data.length === 0) {
      if (httpError) throw httpError
      throw new Error(`Invalid tracker response from ${this.announceUrl}`)
    }

    let decoded: BencodeResponse
    try {
      decoded = bencode.decode(data) as BencodeResponse
    } catch (err) {
      if (httpError) throw httpError
      throw new Error(
        `Error decoding tracker response: ${err instanceof Error ? err.message : String(err)}`
      )
    }
    const failure = trackerMessage(decoded['failure reason'])
    if (failure) {
      const field = decoded['retry in']
      const value = field instanceof Uint8Array ? arr2text(field) : field
      const minutes = typeof value === 'string' && /^\d+$/.test(value) ? Number(value) : value
      if (
        value === 'never' ||
        (typeof minutes === 'number' && Number.isSafeInteger(minutes) && minutes > 0)
      ) {
        const delay = typeof minutes === 'number' ? minutes * 60_000 : Infinity
        if (announce || this._retryAt.size < 256) this._retryAt.set(key, Date.now() + delay)
        if (announce && this.interval)
          this.setInterval(delay === Infinity ? 0 : Math.min(delay, 2_147_483_647))
      }
      if (httpError) throw httpError
      debug(`failure from ${requestUrl} (${failure})`)
      throw new Error(failure)
    }

    if (httpError) throw httpError
    const warning = trackerMessage(decoded['warning message'])
    if (warning) {
      debug(`warning from ${requestUrl} (${warning})`)
      this.client.emit('warning', new Error(warning))
    }

    debug(`response from ${requestUrl}`)

    return decoded
  }

  _onAnnounceResponse(data: BencodeResponse): void {
    const interval = data.interval || data['min interval']
    if (interval) this.setInterval(interval * 1000)

    const trackerId = data['tracker id']
    if (trackerId) {
      this._trackerId =
        typeof trackerId === 'string' ? trackerId : Buffer.from(trackerId).toString('latin1')
    }

    const raw = data['external ip']
    const response = Object.assign({}, data, {
      externalIp:
        raw instanceof Uint8Array && (raw.length === 4 || raw.length === 16)
          ? unpackIp(raw)
          : undefined,
      announce: this.announceUrl,
      infoHash: !data.info_hash
        ? this.client.infoHash
        : typeof data.info_hash === 'string'
          ? bin2hex(data.info_hash)
          : arr2hex(data.info_hash),
    })
    this.client.emit('update', response)

    let addrs: string[]
    if (ArrayBuffer.isView(data.peers)) {
      try {
        addrs = compact2stringMulti(Buffer.from(data.peers as Uint8Array))
      } catch (err) {
        this.client.emit('warning', err)
        return
      }
      addrs.forEach((addr) => {
        this.client.emit('peer', addr)
      })
    } else if (Array.isArray(data.peers)) {
      data.peers.forEach((peer) => {
        const ip = typeof peer.ip === 'string' ? peer.ip : arr2text(peer.ip)
        this.client.emit(
          'peer',
          `${ip.includes(':') && !ip.startsWith('[') ? `[${ip}]` : ip}:${peer.port}`
        )
      })
    }

    if (ArrayBuffer.isView(data.peers6)) {
      try {
        if (data.peers6.byteLength % 18 !== 0) throw new Error('Invalid peers6 length')
        addrs = compact2stringMulti6(Buffer.from(data.peers6 as Uint8Array))
      } catch (err) {
        this.client.emit('warning', err)
        return
      }
      addrs.forEach((addr) => {
        this.client.emit('peer', addr)
      })
    } else if (Array.isArray(data.peers6)) {
      data.peers6.forEach((peer) => {
        const address = typeof peer.ip === 'string' ? peer.ip : arr2text(peer.ip)
        const ip = address.includes(':') && !address.startsWith('[') ? `[${address}]` : address
        this.client.emit('peer', `${ip}:${peer.port}`)
      })
    }
  }

  _onScrapeResponse(data: BencodeResponse): void {
    const files = data.files ?? data.host ?? {}

    const keys = Object.keys(files)
    if (keys.length === 0) {
      this.client.emit('warning', new Error('invalid scrape response'))
      return
    }

    keys.forEach((_infoHash) => {
      const infoHash = /^[a-f0-9]{40}$/i.test(_infoHash)
        ? _infoHash.toLowerCase()
        : _infoHash.length === 20
          ? bin2hex(_infoHash)
          : arr2hex(text2arr(_infoHash) as Uint8Array)

      const response = Object.assign({}, files[_infoHash], {
        announce: this.announceUrl,
        infoHash,
      })
      this.client.emit('scrape', response)
    })
  }
}
