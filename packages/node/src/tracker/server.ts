import { isIP } from 'node:net'
import { promisify } from 'node:util'
import dgram, { type RemoteInfo } from 'dgram'
import http, { IncomingMessage, ServerResponse, Server as HttpServer } from 'http'

import bencode from 'bencode'
import Debug from 'debug'
import { EventEmitter } from 'eventemitter3'
import peerid from 'bittorrent-peerid'
import { WebSocketServer, type WebSocket } from 'ws'
import { hex2bin } from 'uint8-util'

import { packIp, string2compact } from '@z-torrent/core/utils'
import * as common from '@z-torrent/core/tracker/common'

import { Swarm, type PeerData } from './server/swarm.js'
import { parseHttpRequest } from './server/parse-http.js'
import { parseUdpRequest } from './server/parse-udp.js'
import { parseWebSocketRequest } from './server/parse-websocket.js'

const debug = Debug('@z-torrent/node:tracker:server')

interface WebSocketWithExtra extends WebSocket {
  upgradeReq?: IncomingMessage | null
  peerId?: string | null
  infoHashes?: string[]
  onSend?: (err?: Error | null) => void
  onMessageBound?: (params: unknown) => void
  onErrorBound?: (err: Error) => void
  onCloseBound?: () => void
  destroyed?: boolean
  ip?: string | undefined
  port?: number | undefined
  addr?: string | undefined
  headers?: IncomingMessage['headers'] | undefined
}

interface ServerOptions {
  interval?: number
  trustProxy?: boolean
  http?: boolean | Record<string, unknown>
  udp?: boolean | Record<string, unknown>
  ws?: boolean | Record<string, unknown>
  stats?: boolean
  filter?: (infoHash: string, params: RequestParams, cb: (err?: Error) => void) => void
  peersCacheLength?: number | undefined
  peersCacheTtl?: number | undefined
}

interface RequestParams {
  action?: number
  info_hash?: string | string[]
  peer_id?: string
  port?: number | undefined
  left?: number
  uploaded?: number
  downloaded?: number
  event?: string | undefined
  numwant?: number
  compact?: number
  addr?: string | undefined
  ip?: string | undefined
  type?: 'http' | 'udp' | 'ws'
  transactionId?: number
  urlData?: string
  connectionId?: Uint8Array
  socket?: WebSocketWithExtra
  httpReq?: IncomingMessage
  httpRes?: ServerResponse
  offers?: Array<{ offer: RTCSessionDescriptionInit; offer_id: string }>
  candidate?: RTCIceCandidateInit
  answer?: RTCSessionDescriptionInit
  offer_id?: string
  to_peer_id?: string
}

interface ListedPeer {
  'peer id': string
  ip?: string | undefined
  port?: number | undefined
}

interface AnnounceResponse {
  action: typeof common.ACTIONS.ANNOUNCE
  interval: number
  complete: number
  incomplete: number
  peers: PeerData[] | Uint8Array | ListedPeer[]
  peers6?: Uint8Array
}

interface ScrapeResponse {
  action: typeof common.ACTIONS.SCRAPE
  files: Record<
    string,
    { complete: number; incomplete: number; downloaded: number; downloaders: number }
  >
  flags: { min_request_interval: number }
}

type TrackerResponse = AnnounceResponse | ScrapeResponse | { action: typeof common.ACTIONS.CONNECT }
type UdpResponse = (
  | TrackerResponse
  | { action: typeof common.ACTIONS.ERROR; 'failure reason': string }
) & { transactionId: number; connectionId: Uint8Array }

export class Server extends EventEmitter {
  intervalMs: number
  _trustProxy: boolean
  _filter?: (infoHash: string, params: RequestParams, cb: (err?: Error) => void) => void
  peersCacheLength?: number | undefined
  peersCacheTtl?: number | undefined
  _listenCalled: boolean
  listening: boolean
  destroyed: boolean
  torrents: Record<string, Swarm>
  http: HttpServer | null
  udp4: dgram.Socket | null
  udp6: dgram.Socket | null
  udp: dgram.Socket | null
  ws: WebSocketServer | null

  static Swarm = Swarm
  #pendingListeners = 0

  constructor(opts: ServerOptions = {}) {
    super()

    const onListening = (): void => {
      this.#pendingListeners -= 1
      if (this.#pendingListeners === 0) {
        this.listening = true
        debug('listening')
        this.emit('listening')
      }
    }

    debug('new server %s', JSON.stringify(opts))

    this.intervalMs = opts.interval ? opts.interval : 10 * 60 * 1000 // 10 min

    this._trustProxy = !!opts.trustProxy
    if (typeof opts.filter === 'function') this._filter = opts.filter

    this.peersCacheLength = opts.peersCacheLength
    this.peersCacheTtl = opts.peersCacheTtl

    this._listenCalled = false
    this.listening = false
    this.destroyed = false
    this.torrents = {}

    this.http = null
    this.udp4 = null
    this.udp6 = null
    this.udp = null
    this.ws = null

    if (opts.http !== false) {
      this.http = http.createServer(isObject(opts.http) ? opts.http : {})
      this.http.on('error', (err) => {
        this._onError(err)
      })
      this.http.on('listening', onListening)

      queueMicrotask(() => {
        this.http!.on('request', (req, res) => {
          if (res.headersSent) return
          this.onHttpRequest(req, res)
        })
      })
    }

    if (opts.udp !== false) {
      this.udp4 = this.udp = dgram.createSocket({
        type: 'udp4',
        reuseAddr: true,
        ...(isObject(opts.udp) ? opts.udp : {}),
      })
      this.udp4.on('message', (msg, rinfo) => {
        this.onUdpRequest(msg, rinfo)
      })
      this.udp4.on('error', (err) => {
        this._onError(err)
      })
      this.udp4.on('listening', onListening)

      this.udp6 = dgram.createSocket({
        type: 'udp6',
        ipv6Only: true,
        reuseAddr: true,
        ...(isObject(opts.udp) ? opts.udp : {}),
      })
      this.udp6.on('message', (msg, rinfo) => {
        this.onUdpRequest(msg, rinfo)
      })
      this.udp6.on('error', (err) => {
        this._onError(err)
      })
      this.udp6.on('listening', onListening)
    }

    if (opts.ws !== false) {
      const noServer = isObject(opts.ws) && opts.ws['noServer']
      if (!this.http && !noServer) {
        this.http = http.createServer()
        this.http.on('error', (err) => {
          this._onError(err)
        })
        this.http.on('listening', onListening)

        queueMicrotask(() => {
          this.http!.on('request', (_req, res) => {
            if (res.headersSent) return
            res.statusCode = 404
            res.end('404 Not Found')
          })
        })
      }
      this.ws = new WebSocketServer({
        server: noServer ? undefined : this.http!,
        perMessageDeflate: false,
        clientTracking: false,
        ...(isObject(opts.ws) ? opts.ws : {}),
      })
      this.ws.address = () => {
        if (noServer) {
          throw new Error('address() unavailable with { noServer: true }')
        }
        return this.http!.address()
      }

      this.ws.on('error', (err) => {
        this._onError(err)
      })
      this.ws.on('connection', (socket: WebSocketWithExtra, req) => {
        socket.upgradeReq = req
        this.onWebSocketConnection(socket)
      })
    }

    if (opts.stats !== false) {
      if (!this.http) {
        this.http = http.createServer()
        this.http.on('error', (err) => {
          this._onError(err)
        })
        this.http.on('listening', onListening)
      }

      this.http.on('request', (req, res) => {
        if (res.headersSent) return
        this._handleStats(req, res)
      })
    }
  }

  _onError(err: Error): void {
    this.emit('error', err)
  }

  _handleStats(req: IncomingMessage, res: ServerResponse): void {
    const infoHashes = Object.keys(this.torrents)
    let activeTorrents = 0
    interface PeerStats {
      ipv4: boolean
      ipv6: boolean
      seeder: boolean
      leecher: boolean
      peerId: string
      client: ReturnType<typeof peerid>
    }
    const allPeers: Record<string, PeerStats> = {}

    function countPeers(filterFunction: (peer: PeerStats) => boolean): number {
      let count = 0
      for (const peer of Object.values(allPeers)) if (filterFunction(peer)) count++
      return count
    }

    function groupByClient(): Record<string, Record<string, number>> {
      const clients = Object.create(null) as Record<string, Record<string, number>>
      for (const peer of Object.values(allPeers)) {
        const client = (clients[peer.client.client] ??= Object.create(null) as Record<
          string,
          number
        >)
        const version =
          peer.client.version || Buffer.from(peer.peerId, 'hex').toString().substring(0, 8)
        client[version] = (client[version] ?? 0) + 1
      }
      return clients
    }

    function printClients(clients: Record<string, Record<string, number>>): string {
      let html = '<ul>\n'
      for (const [name, client] of Object.entries(clients)) {
        for (const [version, count] of Object.entries(client)) {
          html += `<li><strong>${name}</strong> ${version} : ${count}</li>\n`
        }
      }
      html += '</ul>'
      return html
    }

    if (req.method === 'GET' && (req.url === '/stats' || req.url === '/stats.json')) {
      infoHashes.forEach((infoHash) => {
        const peers = this.torrents[infoHash]?.peers
        if (!peers) return
        const keys = peers.keys
        if (keys.length > 0) activeTorrents++

        keys.forEach((peerId) => {
          const peer = peers.peek(peerId)
          if (peer == null) return

          const stats = (allPeers[peerId] ??= {
            peerId: peer.peerId,
            client: peerid(peer.peerId),
            ipv4: false,
            ipv6: false,
            seeder: false,
            leecher: false,
          })
          if (peer.ip?.includes(':')) stats.ipv6 = true
          else stats.ipv4 = true
          if (peer.complete) stats.seeder = true
          else stats.leecher = true
        })
      })

      const isSeederOnly = (peer: PeerStats) => peer.seeder && peer.leecher === false
      const isLeecherOnly = (peer: PeerStats) => peer.leecher && peer.seeder === false
      const isSeederAndLeecher = (peer: PeerStats) => peer.seeder && peer.leecher
      const isIPv4 = (peer: PeerStats) => peer.ipv4
      const isIPv6 = (peer: PeerStats) => peer.ipv6

      const stats = {
        torrents: infoHashes.length,
        activeTorrents,
        peersAll: Object.keys(allPeers).length,
        peersSeederOnly: countPeers(isSeederOnly),
        peersLeecherOnly: countPeers(isLeecherOnly),
        peersSeederAndLeecher: countPeers(isSeederAndLeecher),
        peersIPv4: countPeers(isIPv4),
        peersIPv6: countPeers(isIPv6),
        clients: groupByClient(),
      }

      if (req.url === '/stats.json' || req.headers.accept === 'application/json') {
        res.setHeader('Content-Type', 'application/json')
        res.end(JSON.stringify(stats))
      } else if (req.url === '/stats') {
        res.setHeader('Content-Type', 'text/html')
        res.end(
          `
          <h1>${stats.torrents} torrents (${stats.activeTorrents} active)</h1>
          <h2>Connected Peers: ${stats.peersAll}</h2>
          <h3>Peers Seeding Only: ${stats.peersSeederOnly}</h3>
          <h3>Peers Leeching Only: ${stats.peersLeecherOnly}</h3>
          <h3>Peers Seeding & Leeching: ${stats.peersSeederAndLeecher}</h3>
          <h3>IPv4 Peers: ${stats.peersIPv4}</h3>
          <h3>IPv6 Peers: ${stats.peersIPv6}</h3>
          <h3>Clients:</h3>
          ${printClients(stats.clients)}
        `.replace(/^\s+/gm, '')
        )
      }
    }
  }

  listen(
    portOrCallback: number | string | { http?: number; udp?: number } | (() => void) = 0,
    hostOrCallback?:
      | string
      | { http?: string | undefined; udp?: string | undefined; udp6?: string | undefined }
      | (() => void),
    callback?: () => void
  ): void {
    if (this._listenCalled || this.listening) throw new Error('server already listening')
    this._listenCalled = true
    const onListening =
      typeof portOrCallback === 'function'
        ? portOrCallback
        : typeof hostOrCallback === 'function'
          ? hostOrCallback
          : callback
    if (onListening) this.once('listening', onListening)
    const port = typeof portOrCallback === 'function' ? 0 : portOrCallback
    const hostname = typeof hostOrCallback === 'function' ? undefined : hostOrCallback
    const httpPort = typeof port === 'object' ? (port.http ?? 0) : Number(port)
    const udpPort = typeof port === 'object' ? (port.udp ?? 0) : Number(port)
    const httpHostname = typeof hostname === 'object' ? hostname.http : hostname
    const udp4Hostname = typeof hostname === 'object' ? hostname.udp : hostname
    const udp6Hostname = typeof hostname === 'object' ? hostname.udp6 : hostname

    if (typeof hostname === 'string') {
      if (isIP(hostname) === 6) this.udp4 = this.udp = null
      if (isIP(hostname) === 4) this.udp6 = null
    }
    this.#pendingListeners = [this.http, this.udp4, this.udp6].filter(Boolean).length
    if (this.http) this.http.listen(httpPort, httpHostname)
    if (this.udp4) this.udp4.bind(udpPort, udp4Hostname)
    if (this.udp6) this.udp6.bind(udpPort, udp6Hostname)
  }

  close(cb: () => void = noop): void {
    debug('close')

    this.listening = false
    this.destroyed = true

    if (this.udp4) {
      try {
        this.udp4.close()
      } catch {
        // The listener may already be closed.
      }
    }

    if (this.udp6) {
      try {
        this.udp6.close()
      } catch {
        // The listener may already be closed.
      }
    }

    if (this.ws) {
      try {
        this.ws.close()
      } catch {
        // The listener may already be closed.
      }
    }

    if (this.http) this.http.close(cb)
    else cb()
  }

  createSwarm(infoHash: string | Uint8Array, cb: (err: Error | null, swarm: Swarm) => void): void {
    if (ArrayBuffer.isView(infoHash)) infoHash = (infoHash as Buffer).toString('hex')

    queueMicrotask(() => {
      const swarm = (this.torrents[infoHash as string] = new Server.Swarm(infoHash as string, this))
      cb(null, swarm)
    })
  }

  getSwarm(
    infoHash: string | Uint8Array,
    cb: (err: Error | null, swarm: Swarm | undefined) => void
  ): void {
    if (ArrayBuffer.isView(infoHash)) infoHash = (infoHash as Buffer).toString('hex')

    queueMicrotask(() => {
      cb(null, this.torrents[infoHash as string])
    })
  }

  onHttpRequest(
    req: IncomingMessage,
    res: ServerResponse,
    opts: { trustProxy?: boolean } = {}
  ): void {
    opts.trustProxy = opts.trustProxy || this._trustProxy

    let params: RequestParams
    try {
      params = parseHttpRequest(req, opts) as RequestParams
      params.httpReq = req
      params.httpRes = res
    } catch (err) {
      res.end(
        bencode.encode({
          'failure reason': err instanceof Error ? err.message : String(err),
        })
      )

      this.emit('warning', err)
      return
    }

    this._onRequest(params, (err, response) => {
      if (this.destroyed) return void res.end()
      if (err || !response) {
        const failure = err ?? new Error('Empty tracker response')
        this.emit('warning', failure)
        res.end(bencode.encode({ 'failure reason': failure.message }))
        return
      }
      if ('files' in response) {
        // BEP 48 uses raw 20-byte dictionary keys in byte order.
        const chunks: Uint8Array[] = [Buffer.from('d5:filesd')]
        for (const hash of Object.keys(response.files).sort()) {
          chunks.push(
            Buffer.from('20:'),
            Buffer.from(hash, 'latin1'),
            bencode.encode(response.files[hash])
          )
        }
        chunks.push(Buffer.from('e5:flags'), bencode.encode(response.flags), Buffer.from('e'))
        res.end(Buffer.concat(chunks))
        return
      }
      const { action: _action, ...body } = response
      const ip = params.ip?.replace(common.REMOVE_IPV4_MAPPED_IPV6_RE, '')
      res.end(
        bencode.encode(
          params.action === common.ACTIONS.ANNOUNCE && ip && isIP(ip)
            ? { ...body, 'external ip': packIp(ip) }
            : body
        )
      )

      if (params!.action === common.ACTIONS.ANNOUNCE) {
        const event = common.EVENT_NAMES[params.event ?? 'update']
        if (event) this.emit(event, params.addr, params)
      }
    })
  }

  onUdpRequest(msg: Buffer, rinfo: RemoteInfo): void {
    let params: ReturnType<typeof parseUdpRequest>
    try {
      params = parseUdpRequest(msg, rinfo)
    } catch (err) {
      this.emit('warning', err)
      return
    }

    this._onRequest(params, (err, response) => {
      if (this.destroyed) return
      if (err) this.emit('warning', err)
      const { transactionId, connectionId } = params
      try {
        const buf = makeUdpPacket(
          response && !err
            ? { ...response, transactionId, connectionId }
            : {
                action: common.ACTIONS.ERROR,
                'failure reason': err?.message ?? 'Empty tracker response',
                transactionId,
                connectionId,
              },
          rinfo.family === 'IPv6'
        )
        const udp = rinfo.family === 'IPv4' ? this.udp4 : this.udp6
        udp!.send(buf, 0, buf.length, rinfo.port, rinfo.address)
      } catch (err) {
        this.emit('warning', err)
      }

      if (!err && params.action === common.ACTIONS.ANNOUNCE) {
        const event = common.EVENT_NAMES[params.event ?? 'update']
        if (event) this.emit(event, params.addr, params)
      }
    })
  }

  onWebSocketConnection(socket: WebSocketWithExtra, opts: { trustProxy?: boolean } = {}): void {
    opts.trustProxy = opts.trustProxy || this._trustProxy

    socket.peerId = null
    socket.infoHashes = []
    socket.onSend = (err) => {
      this._onWebSocketSend(socket, err!)
    }

    socket.onMessageBound = (params) => {
      this._onWebSocketRequest(socket, opts, params)
    }
    socket.on('message', socket.onMessageBound)

    socket.onErrorBound = (err) => {
      this._onWebSocketError(socket, err)
    }
    socket.on('error', socket.onErrorBound)

    socket.onCloseBound = () => {
      this._onWebSocketClose(socket)
    }
    socket.on('close', socket.onCloseBound)
  }

  _onWebSocketRequest(
    socket: WebSocketWithExtra,
    opts: { trustProxy?: boolean },
    paramsData: unknown
  ): void {
    let params: RequestParams
    try {
      params = parseWebSocketRequest(socket, opts, paramsData as string) as RequestParams
    } catch (err) {
      socket.send(
        JSON.stringify({
          'failure reason': err instanceof Error ? err.message : String(err),
        }),
        socket.onSend
      )

      this.emit('warning', err)
      return
    }

    // Late signaling after a stop must not re-register the peer in the swarm.
    if (
      (params.answer || params.candidate) &&
      !socket.infoHashes?.includes(params.info_hash as string)
    ) {
      return
    }
    if (!socket.peerId && params.peer_id) socket.peerId = params.peer_id

    this._onRequest(params, (err, response) => {
      if (this.destroyed || socket.destroyed) return
      if (err) {
        socket.send(
          JSON.stringify({
            action: params!.action === common.ACTIONS.ANNOUNCE ? 'announce' : 'scrape',
            'failure reason': err instanceof Error ? err.message : String(err),
            info_hash: hex2bin(params!.info_hash as string),
          }),
          socket.onSend
        )

        this.emit('warning', err)
        return
      }

      if (!response) return
      let peers: PeerData[] = []
      let payload
      if (response.action === common.ACTIONS.ANNOUNCE && typeof params.info_hash === 'string') {
        const { peers: candidates, ...fields } = response
        if (Array.isArray(candidates)) {
          peers = candidates.filter((peer): peer is PeerData => 'peerId' in peer)
        }
        if (params.event !== 'stopped' && !socket.infoHashes!.includes(params.info_hash)) {
          socket.infoHashes!.push(params.info_hash)
        }
        payload = {
          ...fields,
          action: 'announce',
          info_hash: hex2bin(params.info_hash),
          interval: Math.ceil(this.intervalMs / 1000 / 5),
        }
      } else {
        payload = { ...response, action: 'scrape' }
      }
      if (!params.answer && !params.candidate) {
        socket.send(JSON.stringify(payload), socket.onSend)
        debug('sent response %s to %s', JSON.stringify(payload), params.peer_id)
      }

      const offers = params.offers
      if (offers) {
        debug('got %s offers from %s', offers.length, params!.peer_id)
        debug('got %s peers from swarm %s', peers.length, params!.info_hash)
        peers.forEach((peer: PeerData, i: number) => {
          if (!peer.socket || !offers[i]) return
          peer.socket.send(
            JSON.stringify({
              action: 'announce',
              offer: offers[i].offer,
              offer_id: offers[i].offer_id,
              peer_id: hex2bin(params!.peer_id!),
              info_hash: hex2bin(params!.info_hash as string),
            }),
            peer.socket.onSend
          )
          debug('sent offer to %s from %s', peer.peerId, params!.peer_id)
        })
      }

      const done = () => {
        if (params!.action === common.ACTIONS.ANNOUNCE) {
          const event = common.EVENT_NAMES[params.event ?? 'update']
          if (event) this.emit(event, params.peer_id, params)
        }
      }

      if (params.answer) {
        debug('got answer %s from %s', JSON.stringify(params.answer), params!.peer_id)

        this.getSwarm(params!.info_hash as string, (err, swarm) => {
          if (this.destroyed) return
          if (err) return void this.emit('warning', err)
          if (!swarm) {
            return void this.emit('warning', new Error('no swarm with that `info_hash`'))
          }
          const toPeer = params.to_peer_id ? swarm.peers.get(params.to_peer_id) : undefined
          if (!toPeer?.socket) {
            debug('dropping answer: no peer for to_peer_id=%s (evicted or race)', params.to_peer_id)
            return
          }
          if (!toPeer.socket) return

          toPeer.socket.send(
            JSON.stringify({
              action: 'announce',
              answer: params.answer,
              offer_id: params.offer_id,
              peer_id: hex2bin(params!.peer_id!),
              info_hash: hex2bin(params!.info_hash as string),
            }),
            toPeer.socket.onSend
          )
          debug('sent answer to %s from %s', toPeer.peerId, params!.peer_id)

          done()
        })
      } else if (params.candidate) {
        debug('got ICE candidate from %s for offer_id=%s', params!.peer_id, params.offer_id)

        this.getSwarm(params!.info_hash as string, (err, swarm) => {
          if (this.destroyed) return
          if (err) return void this.emit('warning', err)
          if (!swarm) {
            return void this.emit('warning', new Error('no swarm with that `info_hash`'))
          }
          const toPeer = params.to_peer_id ? swarm.peers.get(params.to_peer_id) : undefined
          if (!toPeer?.socket) {
            debug(
              'dropping candidate: no peer for to_peer_id=%s (evicted or race)',
              params.to_peer_id
            )
            return
          }
          if (!toPeer.socket) return

          toPeer.socket.send(
            JSON.stringify({
              action: 'announce',
              candidate: params.candidate,
              offer_id: params.offer_id,
              peer_id: hex2bin(params!.peer_id!),
              info_hash: hex2bin(params!.info_hash as string),
            }),
            toPeer.socket.onSend
          )
          debug('sent candidate to %s from %s', toPeer.peerId, params!.peer_id)

          done()
        })
      } else {
        done()
      }
    })
  }

  _onWebSocketSend(socket: WebSocketWithExtra, err: Error): void {
    if (err) this._onWebSocketError(socket, err)
  }

  _onWebSocketClose(socket: WebSocketWithExtra): void {
    debug('websocket close %s', socket.peerId)
    socket.destroyed = true

    const peerId = socket.peerId
    if (peerId) {
      socket.infoHashes!.slice(0).forEach((infoHash) => {
        const swarm = this.torrents[infoHash]
        if (swarm) {
          swarm.announce(
            {
              type: 'ws',
              event: 'stopped',
              numwant: 0,
              peer_id: peerId,
            },
            () => {}
          )
        }
      })
    }

    socket.onSend = noop
    socket.on('error', noop)

    socket.peerId = null
    delete socket.infoHashes

    if (typeof socket.onMessageBound === 'function') {
      socket.removeListener('message', socket.onMessageBound)
    }
    delete socket.onMessageBound

    if (typeof socket.onErrorBound === 'function') {
      socket.removeListener('error', socket.onErrorBound)
    }
    delete socket.onErrorBound

    if (typeof socket.onCloseBound === 'function') {
      socket.removeListener('close', socket.onCloseBound)
    }
    delete socket.onCloseBound
  }

  _onWebSocketError(socket: WebSocketWithExtra, err: Error): void {
    debug('websocket error %s', err.message || err)
    this.emit('warning', err)
    this._onWebSocketClose(socket)
  }

  _onRequest(
    params: RequestParams,
    cb: (err: Error | null, response?: TrackerResponse) => void
  ): void {
    if (params && params.action === common.ACTIONS.CONNECT) {
      cb(null, { action: common.ACTIONS.CONNECT })
    } else if (params && params.action === common.ACTIONS.ANNOUNCE) {
      this._onAnnounce(params, cb)
    } else if (params && params.action === common.ACTIONS.SCRAPE) {
      this._onScrape(params, cb)
    } else {
      cb(new Error('Invalid action'))
    }
  }

  _onAnnounce(
    params: RequestParams,
    cb: (err: Error | null, response?: AnnounceResponse) => void
  ): void {
    const getOrCreateSwarm = (cb: (err: Error | null, swarm?: Swarm) => void): void => {
      this.getSwarm(params!.info_hash as string, (err, swarm) => {
        if (err) return cb(err)
        if (swarm) return cb(null, swarm)
        this.createSwarm(params!.info_hash as string, (err, swarm) => {
          if (err) return cb(err)
          cb(null, swarm)
        })
      })
    }
    const announce = (swarm: Swarm): void => {
      if (!params!.event || params!.event === 'empty') params!.event = 'update'
      const { type, event, numwant, peer_id } = params
      if (!type || !peer_id || numwant === undefined)
        return cb(new Error('invalid announce parameters'))
      if (
        event !== 'started' &&
        event !== 'stopped' &&
        event !== 'completed' &&
        event !== 'update' &&
        event !== 'paused'
      )
        return cb(new Error('invalid event'))
      swarm.announce({ ...params, type, event, numwant, peer_id }, (err, response) => {
        if (err) return cb(err)
        if (!response) return cb(new Error('no response'))

        const resp: AnnounceResponse = {
          interval: Math.ceil(this.intervalMs / 1000),
          ...response,
          action: common.ACTIONS.ANNOUNCE,
        }

        if (params!.compact === 1) {
          const peers = response.peers

          resp.peers = string2compact(
            peers
              .filter((peer) => peer.ip && common.IPV4_RE.test(peer.ip))
              .map((peer) => `${peer.ip}:${peer.port}`)
          )
          resp.peers6 = string2compact(
            peers
              .filter((peer) => peer.ip && common.IPV6_RE.test(peer.ip))
              .map((peer) => `[${peer.ip}]:${peer.port}`)
          )
        } else if (params!.compact === 0) {
          resp.peers = response.peers.map((peer) => ({
            'peer id': hex2bin(peer.peerId),
            ip: peer.ip,
            port: peer.port,
          }))
        }

        cb(null, resp)
      })
    }

    if (this._filter) {
      this._filter(params.info_hash as string, params, (err) => {
        if (err) return cb(err)

        getOrCreateSwarm((err, swarm) => {
          if (err) return cb(err)
          announce(swarm!)
        })
      })
    } else {
      getOrCreateSwarm((err, swarm) => {
        if (err) return cb(err)
        announce(swarm!)
      })
    }
  }

  _onScrape(
    params: RequestParams,
    cb: (err: Error | null, response?: ScrapeResponse) => void
  ): void {
    void this.#scrape(params).then(
      (response) => cb(null, response),
      (err: unknown) => cb(err instanceof Error ? err : new Error(String(err)))
    )
  }

  async #scrape(params: RequestParams): Promise<ScrapeResponse> {
    params.info_hash ??= Object.keys(this.torrents)
    const hashes = typeof params.info_hash === 'string' ? [params.info_hash] : params.info_hash
    const files: ScrapeResponse['files'] = {}
    const getSwarm = promisify(this.getSwarm.bind(this))
    for (const hash of hashes) {
      const swarm = await getSwarm(hash)
      const stats = swarm && (await promisify(swarm.scrape.bind(swarm))(params))
      const complete = stats?.complete ?? 0
      files[hex2bin(hash)] = {
        complete,
        incomplete: stats?.incomplete ?? 0,
        downloaded: stats?.downloaded ?? 0,
        downloaders: stats?.downloaders ?? 0,
      }
    }
    return {
      action: common.ACTIONS.SCRAPE,
      files,
      flags: { min_request_interval: Math.ceil(this.intervalMs / 1000) },
    }
  }
}

function makeUdpPacket(params: UdpResponse, ipv6: boolean): Buffer {
  let packet
  switch (params.action) {
    case common.ACTIONS.CONNECT: {
      packet = Buffer.concat([
        common.toUInt32(common.ACTIONS.CONNECT),
        common.toUInt32(params.transactionId),
        params.connectionId,
      ])
      break
    }
    case common.ACTIONS.ANNOUNCE: {
      const peers = ipv6 ? params.peers6 : params.peers
      if (!(peers instanceof Uint8Array)) throw new Error('UDP requires compact peers')
      packet = Buffer.concat([
        common.toUInt32(common.ACTIONS.ANNOUNCE),
        common.toUInt32(params.transactionId),
        common.toUInt32(params.interval),
        common.toUInt32(params.incomplete),
        common.toUInt32(params.complete),
        peers,
      ])
      break
    }
    case common.ACTIONS.SCRAPE: {
      const scrapeResponse = [
        common.toUInt32(common.ACTIONS.SCRAPE),
        common.toUInt32(params.transactionId),
      ]
      for (const file of Object.values(params.files)) {
        scrapeResponse.push(
          common.toUInt32(file.complete),
          common.toUInt32(file.downloaded),
          common.toUInt32(file.incomplete)
        )
      }
      packet = Buffer.concat(scrapeResponse)
      break
    }
    case common.ACTIONS.ERROR: {
      packet = Buffer.concat([
        common.toUInt32(common.ACTIONS.ERROR),
        common.toUInt32(params.transactionId || 0),
        Buffer.from(String(params['failure reason'])),
      ])
      break
    }
    default:
      throw new Error('Unsupported tracker action')
  }
  return packet
}

function isObject(obj: unknown): obj is Record<string, unknown> {
  return typeof obj === 'object' && obj !== null
}

function noop() {}
