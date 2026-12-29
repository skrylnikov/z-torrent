import { isIPv4 } from 'node:net'

import bencode from 'bencode'

export interface KRpcNode {
  id?: Buffer
  host: string
  port: number
  address?: string
  token?: Buffer
  seen?: number
}

export interface KRpcPeer extends KRpcNode {
  address: string
}

export interface KRpcQuery {
  q: string
  a?: object
}

interface Fields {
  id: Buffer
  info_hash?: Buffer
  target?: Buffer
  token?: Buffer
  implied_port?: number
  port?: number
  values?: Buffer[]
  nodes?: Buffer
  v?: Buffer
  k?: Buffer
  sig?: Buffer
  salt?: Buffer
  seq?: number
  cas?: number
}

export type KRpcMessage =
  | { t: Buffer; y: 'q'; q: string; ro?: number; a: Fields; r?: never }
  | { t: Buffer; y: 'r'; r: Fields; a?: never; q?: never }
  | { t: Buffer; y: 'e'; e: [number, string]; a?: never; r?: never; q?: never }

function bytes(value: unknown): Buffer {
  if (!(value instanceof Uint8Array)) throw new Error('Invalid KRPC byte string')
  return Buffer.from(value.buffer, value.byteOffset, value.byteLength)
}

// Check lengths and nesting before passing an untrusted datagram to the recursive decoder.
function checkFrame(data: Buffer): void {
  let depth = 0
  let pos = 0
  while (pos < data.length) {
    const tag = data[pos]!
    if (tag === 100 || tag === 108) {
      if (++depth > 16) throw new Error('KRPC nesting limit exceeded')
      pos++
    } else if (tag === 101) {
      depth--
      pos++
    } else if (tag === 105) {
      const end = data.indexOf(101, pos + 1)
      if (end < 0 || !/^-?\d+$/.test(data.toString('latin1', pos + 1, end)))
        throw new Error('Invalid KRPC integer')
      pos = end + 1
    } else {
      const colon = data.indexOf(58, pos)
      const size = data.toString('latin1', pos, colon)
      if (!/^\d+$/.test(size)) throw new Error('Invalid KRPC string length')
      pos = colon + 1 + Number(size)
    }
    if (depth <= 0) break
  }
  if (depth !== 0 || pos !== data.length || data[0] !== 100) throw new Error('Invalid KRPC frame')
}

export function decodeMessage(data: Buffer, idLength: number): KRpcMessage {
  checkFrame(data)
  const packet = bencode.decode(data) as Record<string, unknown>
  const t = bytes(packet['t'])
  const y = bytes(packet['y']).toString()
  if (y === 'e') {
    const e = packet['e']
    if (!Array.isArray(e) || typeof e[0] !== 'number') throw new Error('Invalid KRPC error')
    return { t, y, e: [e[0], bytes(e[1]).toString()] }
  }
  if (y !== 'q' && y !== 'r') throw new Error('Invalid KRPC message type')
  const raw = packet[y === 'q' ? 'a' : 'r'] as Record<string, unknown>
  const fields: Fields = { id: bytes(raw['id']) }
  if (fields.id.length !== idLength) throw new Error('Invalid KRPC node ID')
  for (const key of ['info_hash', 'target', 'token', 'nodes', 'v', 'k', 'sig', 'salt'] as const) {
    if (raw[key] !== undefined) fields[key] = bytes(raw[key])
  }
  for (const key of ['port', 'implied_port', 'seq', 'cas'] as const) {
    const n = raw[key]
    if (n === undefined) continue
    if (typeof n !== 'number' || !Number.isSafeInteger(n)) throw new Error('Invalid KRPC number')
    fields[key] = n
  }
  if (Array.isArray(raw['values'])) fields.values = raw['values'].map(bytes)
  return y === 'q'
    ? {
        t,
        y,
        q: bytes(packet['q']).toString(),
        ...(packet['ro'] === 1 ? { ro: 1 } : {}),
        a: fields,
      }
    : { t, y, r: fields }
}

export function encodeNodes(nodes: KRpcNode[], idLength: number): Buffer {
  const parts: Buffer[] = []
  for (const node of nodes) {
    if (node.id?.length !== idLength || !isIPv4(node.host) || !validPort(node.port)) continue
    parts.push(node.id, encodePeer(node.host, node.port))
  }
  return Buffer.concat(parts)
}

export function validPort(port: number): boolean {
  return Number.isInteger(port) && port > 0 && port <= 65535
}

export function decodeNodes(data: Buffer, idLength: number): (KRpcNode & { id: Buffer })[] {
  const nodes = []
  const stride = idLength + 6
  for (let i = 0; i + stride <= data.length; i += stride) {
    const port = data.readUInt16BE(i + idLength + 4)
    if (port)
      nodes.push({ id: data.subarray(i, i + idLength), host: parseIp(data, i + idLength), port })
  }
  return nodes
}

export function encodePeer(host: string, port: number): Buffer {
  const buf = Buffer.allocUnsafe(6)
  const ip = host.split('.')
  for (let i = 0; i < 4; i++) buf[i] = parseInt(ip[i] || '0', 10)
  buf.writeUInt16BE(port, 4)
  return buf
}

export function parseIp(buf: Buffer, offset: number): string {
  return `${buf[offset]}.${buf[offset + 1]}.${buf[offset + 2]}.${buf[offset + 3]}`
}

export function toBuffer(str: Buffer | Uint8Array | string): Buffer {
  if (Buffer.isBuffer(str)) return str
  if (ArrayBuffer.isView(str)) return Buffer.from(str.buffer, str.byteOffset, str.byteLength)
  if (typeof str === 'string') return Buffer.from(str, 'hex')
  throw new Error('Pass a buffer or a string')
}
