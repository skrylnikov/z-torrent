import { isIP } from 'node:net'

import bencode from 'bencode'

import { packIp, unpackIp } from '@z-torrent/core/utils'

export interface KRpcNode {
  id?: Buffer
  host: string
  port: number
  address?: string
  token?: Buffer
  seen?: number
  family?: 4 | 6
}

export interface KRpcPeer extends KRpcNode {
  address: string
}

export interface KRpcQuery {
  c?: Buffer
  q: string
  a?: object
}

export type DhtValue = Buffer | { ih: Buffer } | { encoded: Buffer }

interface Fields {
  id: Buffer
  info_hash?: Buffer
  target?: Buffer
  token?: Buffer
  seed?: number
  noseed?: number
  scrape?: number
  samples?: Buffer
  interval?: number
  num?: number
  BFsd?: Buffer
  BFpe?: Buffer
  implied_port?: number
  port?: number
  values?: Buffer[]
  nodes?: Buffer
  nodes6?: Buffer
  want?: string[]
  v?: DhtValue
  k?: Buffer
  sig?: Buffer
  salt?: Buffer
  seq?: number
  cas?: number
}

export type KRpcMessage = { c?: Buffer } & (
  | { t: Buffer; y: 'q'; q: string; ro?: number; a: Fields; r?: never }
  | { t: Buffer; y: 'r'; ip?: Buffer; r: Fields; a?: never; q?: never }
  | { t: Buffer; y: 'e'; ip?: Buffer; e: [number, string]; a?: never; r?: never; q?: never }
)

type SignedValue = Pick<Fields, 'seq' | 'salt'> & { v: DhtValue }

export function encodeSigData(msg: SignedValue): Buffer {
  const header = bencode.encode({ ...(msg.salt?.length && { salt: msg.salt }), seq: msg.seq ?? 0 })
  return Buffer.concat([header.subarray(1, -1), Buffer.from('1:v'), encodeValue(msg.v)])
}

export function encodeValue(value: DhtValue): Buffer {
  return 'encoded' in value ? value.encoded : Buffer.from(bencode.encode(value))
}

function bytes(value: unknown): Buffer {
  if (!(value instanceof Uint8Array)) throw new Error('Invalid KRPC byte string')
  return Buffer.from(value.buffer, value.byteOffset, value.byteLength)
}

// Keep the signed value opaque. Decoding it into JS would lose binary keys and large integers.
function scan(data: Buffer, frame: boolean): Buffer | undefined {
  let pos = 0
  let value: Buffer | undefined
  let channel = false
  const invalid = (): never => {
    throw new Error('Invalid bencoded value')
  }
  const string = (): Buffer => {
    const colon = data.indexOf(58, pos)
    if (colon < 0) return invalid()
    const size = data.toString('latin1', pos, colon)
    if (!/^(0|[1-9]\d*)$/.test(size)) return invalid()
    pos = colon + 1 + Number(size)
    if (pos > data.length) return invalid()
    return data.subarray(colon + 1, pos)
  }
  const read = (depth: number, canonical: boolean, fields = false): void => {
    const tag = data[pos]
    if (tag === 105) {
      const end = data.indexOf(101, pos + 1)
      if (end < 0 || !/^(0|-?[1-9]\d*)$/.test(data.toString('latin1', pos + 1, end)))
        return invalid()
      pos = end + 1
      return
    }
    if (tag !== 100 && tag !== 108) {
      string()
      return
    }
    if (depth >= 16) throw new Error('KRPC nesting limit exceeded')
    pos++
    let previous: Buffer | undefined
    while (data[pos] !== 101) {
      if (tag === 108) {
        read(depth + 1, canonical)
        continue
      }
      const key = string()
      if (canonical && previous && key.compare(previous) <= 0) return invalid()
      previous = key
      const code = key.length === 1 ? key[0] : undefined
      if (frame && !depth && code === 99) {
        if (channel) throw new Error('Duplicate BEP 50 channel')
        channel = true
      }
      const start = pos
      const item = fields && code === 118
      read(depth + 1, canonical || item, frame && !depth && (code === 97 || code === 114))
      if (item) {
        if (value) return invalid()
        value = data.subarray(start, pos)
      }
    }
    pos++
  }
  if (frame && data[0] !== 100) throw new Error('Invalid KRPC frame')
  read(frame ? 0 : 2, !frame)
  if (pos !== data.length) return invalid()
  return value
}

export function decodeValue(data: Buffer): DhtValue {
  if (data.length > 1000) throw new Error('Value too large')
  scan(data, false)
  return unpackValue(data)
}

function unpackValue(data: Buffer): DhtValue {
  if (data[0]! >= 48 && data[0]! <= 57) return data.subarray(data.indexOf(58) + 1)
  if (
    (data.length === 29 && data.subarray(0, 8).equals(Buffer.from('d2:ih20:'))) ||
    (data.length === 41 && data.subarray(0, 8).equals(Buffer.from('d2:ih32:')))
  )
    return { ih: data.subarray(8, -1) }
  return { encoded: data }
}

function replaceValue(data: Buffer, span: Buffer, value: Buffer): Buffer {
  const pos = span.byteOffset - data.byteOffset
  return Buffer.concat([data.subarray(0, pos), value, data.subarray(pos + span.length)])
}

export function encodePacket(packet: object): Uint8Array {
  const fields = ('a' in packet ? packet.a : 'r' in packet ? packet.r : undefined) as
    | Fields
    | undefined
  const data = bencode.encode(packet)
  const v = fields?.v
  if (!v || typeof v !== 'object' || !('encoded' in v)) return data
  const frame = Buffer.from(data)
  return replaceValue(frame, scan(frame, true)!, v.encoded)
}

export function decodeMessage(data: Buffer, idLength: number): KRpcMessage {
  const value = scan(data, true)
  const packet = bencode.decode(
    value ? replaceValue(data, value, Buffer.from('0:')) : data
  ) as Record<string, unknown>
  const t = bytes(packet['t'])
  const y = bytes(packet['y']).toString()
  const channel = packet['c'] === undefined ? {} : { c: bytes(packet['c']) }
  if (channel.c && channel.c.length !== 20) throw new Error('Invalid BEP 50 channel')
  const rawIp = packet['ip']
  const observed =
    rawIp instanceof Uint8Array && (rawIp.length === 6 || rawIp.length === 18)
      ? { ip: bytes(rawIp) }
      : {}
  if (y === 'e') {
    const e = packet['e']
    if (!Array.isArray(e) || typeof e[0] !== 'number') throw new Error('Invalid KRPC error')
    return { t, y, ...channel, ...observed, e: [e[0], bytes(e[1]).toString()] }
  }
  if (y !== 'q' && y !== 'r') throw new Error('Invalid KRPC message type')
  const raw = packet[y === 'q' ? 'a' : 'r'] as Record<string, unknown>
  const fields: Fields = { id: bytes(raw['id']) }
  if (fields.id.length !== idLength) throw new Error('Invalid KRPC node ID')
  for (const key of [
    'samples',
    'BFsd',
    'BFpe',
    'info_hash',
    'target',
    'token',
    'nodes',
    'nodes6',
    'k',
    'sig',
    'salt',
  ] as const) {
    if (raw[key] !== undefined) fields[key] = bytes(raw[key])
  }
  if (value && raw['v'] !== undefined) fields.v = unpackValue(value)
  for (const key of [
    'port',
    'implied_port',
    'seq',
    'cas',
    'seed',
    'noseed',
    'scrape',
    'interval',
    'num',
  ] as const) {
    const n = raw[key]
    if (n === undefined) continue
    if (typeof n !== 'number' || !Number.isSafeInteger(n)) throw new Error('Invalid KRPC number')
    fields[key] = n
  }
  if (Array.isArray(raw['want'])) fields.want = raw['want'].map((flag) => bytes(flag).toString())
  if (Array.isArray(raw['values'])) fields.values = raw['values'].map(bytes)
  return y === 'q'
    ? {
        t,
        y,
        ...channel,
        q: bytes(packet['q']).toString(),
        ...(packet['ro'] === 1 ? { ro: 1 } : {}),
        a: fields,
      }
    : { t, y, ...channel, ...observed, r: fields }
}

export function encodeNodes(nodes: KRpcNode[], idLength: number, family: 4 | 6 = 4): Buffer {
  const parts: Buffer[] = []
  for (const node of nodes) {
    if (node.id?.length !== idLength || isIP(node.host) !== family || !validPort(node.port))
      continue
    parts.push(node.id, encodePeer(node.host, node.port))
  }
  return Buffer.concat(parts)
}

export function validPort(port: number): boolean {
  return Number.isInteger(port) && port > 0 && port <= 65535
}

export function decodeNodes(
  data: Buffer,
  idLength: number,
  family: 4 | 6 = 4
): (KRpcNode & { id: Buffer })[] {
  const nodes = []
  const stride = idLength + (family === 6 ? 18 : 6)
  if (data.length % stride) return []
  for (let i = 0; i < data.length; i += stride) {
    const peer = decodePeer(data.subarray(i + idLength, i + stride))
    if (peer) nodes.push({ id: data.subarray(i, i + idLength), ...peer })
  }
  return nodes
}

export function encodePeer(host: string, port: number): Buffer {
  const ip = packIp(host)
  const buf = Buffer.allocUnsafe(ip.length + 2)
  buf.set(ip)
  buf.writeUInt16BE(port, ip.length)
  return buf
}

export function decodePeer(buf: Buffer): { host: string; port: number } | undefined {
  if (buf.length !== 6 && buf.length !== 18) return
  const port = buf.readUInt16BE(buf.length - 2)
  if (!port) return
  const host = unpackIp(buf.subarray(0, -2))
  if (host.startsWith('::ffff:')) return
  return { host, port }
}

export function toBuffer(str: Buffer | Uint8Array | string): Buffer {
  if (Buffer.isBuffer(str)) return str
  if (ArrayBuffer.isView(str)) return Buffer.from(str.buffer, str.byteOffset, str.byteLength)
  if (typeof str === 'string') return Buffer.from(str, 'hex')
  throw new Error('Pass a buffer or a string')
}
