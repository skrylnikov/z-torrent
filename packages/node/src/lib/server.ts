import http from 'http'
import type { Socket } from 'node:net'
import { pipeline } from 'node:stream'

import { ServerBase, type Request, type ClientWithTorrents } from '@z-torrent/core'
import type { File } from '@z-torrent/core'
import type { ZTManifest } from '@z-torrent/core'

function isAsyncBody(body: unknown): body is AsyncIterable<Uint8Array> {
  return (
    typeof body === 'object' &&
    body !== null &&
    Symbol.asyncIterator in body &&
    typeof body[Symbol.asyncIterator] === 'function'
  )
}

export interface NodeServerOptions {
  origin?: string | false
  hostname?: string
  pathname?: string
  hostingMode?: boolean
  manifest?: ZTManifest
}

export class NodeServer extends ServerBase {
  server: http.Server
  #listenImpl: typeof http.Server.prototype.listen
  #closeImpl: typeof http.Server.prototype.close
  sockets: Set<Socket>

  constructor(client: ClientWithTorrents, opts: NodeServerOptions = {}) {
    super(client, opts)

    this.server = http.createServer()
    this.#listenImpl = this.server.listen.bind(this.server)
    this.server.listen = this.listen.bind(this)
    this.#closeImpl = this.server.close.bind(this.server)
    this.server.close = (cb) => {
      this.close(cb)
      return this.server
    }

    this.sockets = new Set()
    this.closed = false
    this.pathname = opts?.pathname ?? '/z-torrent'
  }

  createFileBody(
    file: File,
    _req: Request,
    range: { start: number; end: number } | null
  ): AsyncIterable<Uint8Array> {
    const opts = range ? { start: range.start, end: range.end } : undefined
    return file[Symbol.asyncIterator](opts)
  }

  wrapRequest(req: http.IncomingMessage, res: http.ServerResponse): void {
    if (
      this.opts.hostname &&
      req.headers.host !== `${this.opts.hostname}:${this.address()?.port}`
    ) {
      req.destroy()
      return
    }

    const url = URL.parse(req.url || '', 'http://example.com')
    if (!url?.pathname.startsWith(this.pathname)) {
      req.destroy()
      return
    }

    const { origin, host, range, 'access-control-request-headers': requestedHeaders } = req.headers
    this.onRequest(
      {
        url: req.url ?? '',
        method: req.method ?? '',
        headers: {
          origin,
          host,
          range,
          'access-control-request-headers': Array.isArray(requestedHeaders)
            ? requestedHeaders.join(', ')
            : requestedHeaders,
        },
      },
      ({ status, headers, body }) => {
        res.writeHead(status, headers)

        if (isAsyncBody(body)) {
          pipeline(body, res, (err) => {
            if (err && !res.destroyed) res.destroy(err)
          })
        } else if (typeof body === 'string' || body instanceof Uint8Array) {
          res.end(body)
        } else {
          res.end()
        }
      }
    ).catch(() => {
      if (res.destroyed || res.writableEnded) return
      if (res.headersSent) return void res.destroy()
      res.writeHead(500, { 'Content-Type': 'text/plain; charset=utf-8' })
      res.end('Internal error')
    })
  }

  onConnection(socket: Socket): void {
    socket.setTimeout(36000000)
    this.sockets.add(socket)
    socket.once('close', () => {
      this.sockets.delete(socket)
    })
  }

  address(): { port: number; family: string; address: string } | null {
    const address = this.server.address()
    return typeof address === 'string' ? null : address
  }

  listen: http.Server['listen'] = (...args: unknown[]): http.Server => {
    this.closed = false
    this.server.on('connection', this.onConnection.bind(this))
    this.server.on('request', this.wrapRequest.bind(this))
    Reflect.apply(this.#listenImpl, this.server, args)
    return this.server
  }

  override close(cb: () => void = () => {}): void {
    this.server.removeAllListeners('connection')
    this.server.removeAllListeners('request')
    this.server.removeAllListeners('listening')
    super.close()
    this.#closeImpl.call(this.server, cb)
  }

  override destroy(cb: () => void = () => {}): void {
    this.sockets.forEach((socket) => {
      socket.destroy()
    })
    super.destroy(cb)
  }
}
