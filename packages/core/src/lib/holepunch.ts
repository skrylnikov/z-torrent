import ipaddr from 'ipaddr.js'

import type Wire from '../protocol/index.js'
import { getUint32, setUint32 } from '../protocol/message-codec.js'
import { PEX_MAX_PEERS, type UtPex } from '../ut-pex/index.js'
import { addrToIPPort } from '../utils/addr-ip-port.js'
import { compact2string, string2compact } from '../utils/string-compact.js'

import type { ZTorrentClient } from './torrent-types.js'

const RENDEZVOUS = 0
const CONNECT = 1
const ERROR = 2
type Contact = Wire & { ut_pex?: UtPex }
interface Swarm {
  client: ZTorrentClient
  wires: Contact[]
  metadata: Uint8Array | null
  private?: boolean
  paused: boolean
  destroyed: boolean
}

function supports(wire: Contact, name = 'ut_holepunch'): boolean {
  const id = wire.peerExtendedMapping[name] ?? 0
  return !wire.destroyed && Number.isInteger(id) && id > 0 && id <= 255
}

function publicIPv4(host: string, port: unknown): port is number {
  return (
    typeof port === 'number' &&
    Number.isInteger(port) &&
    port >= 1024 &&
    port <= 65535 &&
    ipaddr.IPv4.isValidFourPartDecimal(host) &&
    ipaddr.IPv4.parse(host).range() === 'unicast'
  )
}

function endpoint(wire: Contact): string | undefined {
  const host = wire.remoteAddress?.replace(/^::ffff:/i, '')
  const port = wire.type === 'tcpIncoming' ? wire.peerExtendedHandshake['p'] : wire.remotePort
  if (host && publicIPv4(host, port)) return host + ':' + port
  return undefined
}

function send(wire: Contact, type: number, addr: string, error = 0): void {
  const compact = string2compact(addr)
  const data = new Uint8Array(compact.length + 6)
  data[0] = type
  data[1] = compact.length === 6 ? 0 : 1
  data.set(compact, 2)
  setUint32(data, data.length - 4, error)
  wire.extended('ut_holepunch', data)
}

/** BEP 55 over the shared IPv4 µTP listener. */
export class Holepunch {
  #requests = new WeakMap<Contact, number>()
  #attempts: number[] = []

  constructor(
    private readonly swarm: Swarm,
    private readonly connect: (addr: string, v2: boolean) => void
  ) {}

  #enabled(): boolean {
    const { client, paused, destroyed, private: restricted } = this.swarm
    return (
      !!this.swarm.metadata && !paused && !destroyed && !restricted && client.utp && !!client.utPex
    )
  }

  attach(wire: Contact): void {
    const port = this.swarm.client.torrentPort
    if (port) wire.extendedHandshake['p'] = port
    let relayAt = -Infinity
    let connectAt = -Infinity
    const handle = (data: Uint8Array): void => {
      if (!this.#enabled() || !supports(wire) || !endpoint(wire)) return
      if (!(data[1] === 0 && data.length === 12) && !(data[1] === 1 && data.length === 24)) return
      const type = data[0]
      if ((type !== RENDEZVOUS && type !== CONNECT) || getUint32(data, data.length - 4) !== 0)
        return
      const now = performance.now()
      if (type === CONNECT) {
        if (now - connectAt < 5000) return
        connectAt = now
      } else {
        if (now - relayAt < 5000) return
        relayAt = now
      }
      this.#receive(wire, type, compact2string(data.subarray(2, -4)), now)
    }
    wire.use(
      class {
        get name(): string {
          return 'ut_holepunch'
        }
        onHandshake(): void {}
        onExtendedHandshake(): void {}
        onMessage = handle
      }
    )

    const pex = wire.ut_pex!
    let advertised = new Set<string>()
    const refresh = (): boolean => {
      if (!this.#enabled() || !supports(wire) || !supports(wire, 'ut_pex')) return false
      const addr = endpoint(wire)
      if (!addr) return false
      const current = new Set<string>()
      for (const other of this.swarm.wires) {
        if (other === wire || other.v2Swarm !== wire.v2Swarm || !supports(other)) continue
        const remote = endpoint(other)
        if (!remote || remote === addr) continue
        current.add(remote)
        if (!advertised.has(remote)) {
          pex.addPeer(remote, {
            supportsUtp: true,
            supportsUtHolepunch: true,
            supportsV2: wire.v2Swarm,
          })
        }
        if (current.size >= PEX_MAX_PEERS) break
      }
      for (const remote of advertised) {
        if (!current.has(remote)) pex.dropPeer(remote)
      }
      advertised = current
      return true
    }
    const start = (name: string | number): void => {
      if (name !== 'handshake' || !supports(wire) || !supports(wire, 'ut_pex')) return
      wire.off('extended', start)
      pex.start(refresh)
      if (refresh()) pex.sendMessage()
    }
    wire.on('extended', start)
  }

  rendezvous(addr: string, v2: boolean): void {
    if (!this.#enabled() || !publicIPv4(...addrToIPPort(addr))) return
    const now = performance.now()
    for (const wire of this.swarm.wires) {
      if (
        wire.v2Swarm !== v2 ||
        !supports(wire) ||
        !supports(wire, 'ut_pex') ||
        !wire.ut_pex?.hasPeer(addr) ||
        !endpoint(wire)
      )
        continue
      if (now - (this.#requests.get(wire) ?? -Infinity) < 60000) continue
      this.#requests.set(wire, now)
      send(wire, RENDEZVOUS, addr)
      return
    }
  }

  #receive(wire: Contact, type: number, addr: string, now: number): void {
    const [host, port] = addrToIPPort(addr)
    const { client, wires } = this.swarm
    const source = endpoint(wire)!
    const local = client.address?.()
    const invalid = !publicIPv4(host, port) || source === addr || client.blocked?.contains(host)
    const self = local?.address === host && local.port === port
    const target = wires.find(
      (peer) => !peer.destroyed && peer.v2Swarm === wire.v2Swarm && endpoint(peer) === addr
    )
    if (type === CONNECT) {
      if (invalid || self || target) return
      this.#attempts = this.#attempts.filter((at) => now - at < 10000)
      if (this.#attempts.length >= 8) return
      this.#attempts.push(now)
      this.connect(addr, wire.v2Swarm)
      return
    }
    if (invalid) return send(wire, ERROR, addr, 1)
    if (self) return send(wire, ERROR, addr, 4)
    if (!target) return send(wire, ERROR, addr, 2)
    if (!supports(target)) return send(wire, ERROR, addr, 3)
    send(target, CONNECT, source)
    send(wire, CONNECT, addr)
  }
}
