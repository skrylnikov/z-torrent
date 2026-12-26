import net from 'net'

import debugFactory from 'debug'

import { Peer, type ZTorrentCore } from '@z-torrent/core'

import utp, { type UtpServer, type IncomingConnection } from './utp.js'

const debug = debugFactory('@z-torrent/node:conn-pool')

export class ConnPool {
  #client: ZTorrentCore
  #pendingConns: Set<IncomingConnection>
  #onTCPConnectionBound: (conn: net.Socket) => void
  #onUTPConnectionBound: (conn: IncomingConnection) => void
  #onListening: () => void
  #onTCPError: (err: Error) => void
  #onUTPError: (err: Error) => void
  tcpServer: net.Server | null
  utpServer: UtpServer | null = null

  constructor(client: ZTorrentCore, tcpHost?: string) {
    debug('create pool (port %s)', client.torrentPort)

    this.#client = client

    this.#pendingConns = new Set()

    this.#onTCPConnectionBound = (conn: net.Socket) => {
      this.#onConnection(conn, 'tcp')
    }

    this.#onUTPConnectionBound = (conn: IncomingConnection) => {
      this.#onConnection(conn, 'utp')
    }

    this.#onListening = () => {
      this.#client.notifyListening()
    }

    this.#onTCPError = (err: Error) => {
      this.#client.shutdownWithError(err)
    }

    this.#onUTPError = (err: Error) => {
      this.#client.utp = false
      this.#client.emit('error', err)
      if (!this.#client.listening) this.#onListening()
    }

    const tcp = net.createServer()
    this.tcpServer = tcp
    tcp.on('connection', this.#onTCPConnectionBound)
    tcp.on('error', this.#onTCPError)

    tcp.listen({ port: client.torrentPort, ...(tcpHost ? { host: tcpHost } : {}) }, () => {
      if (this.tcpServer !== tcp) return
      const addr = tcp.address() as net.AddressInfo
      debug('creating tcpServer in port %s', addr.port)
      if (this.#client.utp && utp) {
        const server: UtpServer = utp.createServer()
        this.utpServer = server
        this.utpServer.on('connection', this.#onUTPConnectionBound)
        this.utpServer.on('listening', this.#onListening)
        this.utpServer.on('error', this.#onUTPError)

        debug('creating utpServer in port %s', addr.port)
        this.utpServer.listen(addr.port)
        try {
          this.utpServer.setSendBufferSize(1024 * 1024)
          this.utpServer.setRecvBufferSize(1024 * 1024)
        } catch (err) {
          debug('uTP buffer tuning unavailable: %s', err)
        }
      } else {
        this.#onListening()
      }
    })
  }

  destroy(cb?: () => void): void {
    debug('destroy conn pool')

    if (this.utpServer) {
      this.utpServer.removeListener('connection', this.#onUTPConnectionBound)
      this.utpServer.removeListener('listening', this.#onListening)
      this.utpServer.removeListener('error', this.#onUTPError)
    }

    const srv = this.tcpServer
    if (srv) {
      srv.removeListener('connection', this.#onTCPConnectionBound)
      srv.removeListener('error', this.#onTCPError)
    }

    this.#pendingConns.forEach((conn: IncomingConnection) => {
      conn.on('error', noop)
      conn.destroy()
    })

    const servers = [srv, this.utpServer].filter((server) => server !== null)
    let pending = servers.length
    const onClose = (): void => {
      if (--pending === 0) cb?.()
    }
    if (!pending && cb) queueMicrotask(cb)
    for (const server of servers) {
      try {
        if (!('firewall' in server) || !server.connections?.length) {
          server.close(onClose)
          continue
        }
        // Native uTP can wait for a FIN acknowledgement after the remote socket is gone.
        // Stop accepting peers and let it drain without holding up client shutdown.
        server.firewall(true)
        let finished = false
        const finish = (): void => {
          if (finished) return
          finished = true
          clearTimeout(timer)
          onClose()
        }
        const timer = setTimeout(() => {
          server.unref()
          finish()
        }, 1000)
        server.close(finish)
      } catch {
        queueMicrotask(onClose)
      }
    }

    this.tcpServer = null
    this.utpServer = null
    this.#pendingConns = new Set()
  }

  address(): { address: string; port: number } | null {
    const s = this.tcpServer
    if (!s) return null
    const a = s.address()
    if (a === null || typeof a === 'string') return null
    return { address: a.address, port: a.port }
  }

  #onConnection(conn: IncomingConnection, type: 'tcp' | 'utp'): void {
    const onPe3 = async (infoHashHash: string): Promise<void> => {
      const torrent = await this.#client.getTorrentByPe3Hash(infoHashHash)
      if (peer.destroyed) return
      if (torrent) {
        peer.swarm = torrent
        torrent.acceptIncomingPeer(peer)
        peer.onPe3(infoHashHash)
      } else {
        peer.destroy(
          new Error(`Unexpected info hash hash ${infoHashHash} from incoming peer ${peer.id}`)
        )
      }
    }
    const onHandshake = async (infoHash: string, peerId: string): Promise<void> => {
      cleanupPending()

      if (peer.swarm || peer.destroyed) return
      const torrent = await this.#client.get(infoHash)
      if (peer.destroyed) return
      if (torrent) {
        if (!peer.swarm) {
          peer.swarm = torrent
          torrent.acceptIncomingPeer(peer)
        }
        peer.onHandshake(infoHash, peerId)
      } else {
        const err = new Error(`Unexpected info hash ${infoHash} from incoming peer ${peer.id}`)
        peer.destroy(err)
      }
    }
    const cleanupPending = (): void => {
      conn.removeListener('close', cleanupPending)
      wire?.removeListener('handshake', onHandshakeBound)
      this.#pendingConns.delete(conn)
    }

    if (!conn.remoteAddress) {
      conn.on('error', noop)
      conn.destroy()
      return
    }

    this.#pendingConns.add(conn)
    conn.once('close', cleanupPending)

    const peer =
      type === 'utp'
        ? Peer.createUTPIncomingPeer(conn, this.#client.throttleGroups)
        : Peer.createTCPIncomingPeer(conn, this.#client.throttleGroups, {
            secure: this.#client.secure,
          })

    const wire = peer.wire
    if (!wire) {
      conn.destroy()
      return
    }

    const fail = (cause: unknown): void => {
      peer.destroy(cause instanceof Error ? cause : new Error(String(cause)))
    }
    const onHandshakeBound = (infoHash: string, peerId: string): void => {
      onHandshake(infoHash, peerId).catch(fail)
    }
    wire.once('pe3', (hash: string) => {
      onPe3(hash).catch(fail)
    })
    wire.once('handshake', onHandshakeBound)
  }

  static UTP_SUPPORT = typeof utp?.createServer === 'function'
}

function noop(): void {}
