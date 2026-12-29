import type Wire from './index.js'

export function getUint32(buffer: Uint8Array, at: number = 0): number {
  if (at < 0 || at + 4 > buffer.length) throw new RangeError('Incomplete 32-bit field')
  return (buffer[at]! << 24) | (buffer[at + 1]! << 16) | (buffer[at + 2]! << 8) | buffer[at + 3]!
}

export function setUint32(buffer: Uint8Array, at: number, value: number): void {
  buffer[at] = (value >>> 24) & 0xff
  buffer[at + 1] = (value >>> 16) & 0xff
  buffer[at + 2] = (value >>> 8) & 0xff
  buffer[at + 3] = value & 0xff
}

/** BEP 52 hash request / hash reject payload (binary layout after message id). */
export interface HashWirePayload {
  piecesRoot: Uint8Array
  baseLayer: number
  index: number
  length: number
  proofLayers: number
}

export function encodeHeader(id: number, numbers: number[], dataLength: number): Uint8Array {
  const buffer = new Uint8Array(5 + 4 * numbers.length)

  setUint32(buffer, 0, buffer.length + dataLength - 4)
  buffer[4] = id
  for (let i = 0; i < numbers.length; i++) {
    setUint32(buffer, 5 + 4 * i, numbers[i]!)
  }

  return buffer
}

/** BEP 52 hash messages: id + 32-byte root + four big-endian uint32 + optional tail. */
export function encodeHashMessage(
  id: number,
  piecesRoot: Uint8Array,
  baseLayer: number,
  index: number,
  length: number,
  proofLayers: number,
  trailing: Uint8Array | null
): Uint8Array {
  const trailLen = trailing ? trailing.length : 0
  const bodyAfterLen = 1 + 32 + 16 + trailLen
  const buf = new Uint8Array(4 + bodyAfterLen)
  setUint32(buf, 0, bodyAfterLen)
  buf[4] = id & 0xff
  buf.set(piecesRoot, 5)
  setUint32(buf, 37, baseLayer)
  setUint32(buf, 41, index)
  setUint32(buf, 45, length)
  setUint32(buf, 49, proofLayers)
  if (trailing) buf.set(trailing, 53)
  return buf
}

export function parseHashPayload(buffer: Uint8Array): HashWirePayload | null {
  if (buffer.length < 49) return null
  return {
    piecesRoot: buffer.subarray(1, 33),
    baseLayer: getUint32(buffer, 33),
    index: getUint32(buffer, 37),
    length: getUint32(buffer, 41),
    proofLayers: getUint32(buffer, 45),
  }
}

const MIN_LENGTH: Record<number, number> = {
  4: 5,
  6: 13,
  7: 9,
  8: 13,
  9: 3,
  13: 5,
  16: 13,
  17: 5,
  20: 2,
}

export function dispatchMessage(wire: Wire, buffer: Uint8Array): void {
  const id = buffer[0]
  if (id === undefined) return
  const required = MIN_LENGTH[id]
  if (required !== undefined && buffer.length < required) {
    wire._debug('Truncated wire message %d', id)
    wire.destroy()
    return
  }
  switch (id) {
    case 0:
      return wire._onChoke()
    case 1:
      return wire._onUnchoke()
    case 2:
      return wire._onInterested()
    case 3:
      return wire._onUninterested()
    case 4:
      return wire._onHave(getUint32(buffer, 1))
    case 5:
      return wire._onBitField(buffer.subarray(1))
    case 6:
      return wire._onRequest(getUint32(buffer, 1), getUint32(buffer, 5), getUint32(buffer, 9))
    case 7:
      return wire._onPiece(getUint32(buffer, 1), getUint32(buffer, 5), buffer.subarray(9))
    case 8:
      return wire._onCancel(getUint32(buffer, 1), getUint32(buffer, 5), getUint32(buffer, 9))
    case 9:
      return wire._onPort((buffer[1]! << 8) | buffer[2]!)
    case 0x0d:
      return wire._onSuggest(getUint32(buffer, 1))
    case 0x0e:
      return wire._onHaveAll()
    case 0x0f:
      return wire._onHaveNone()
    case 0x10:
      return wire._onReject(getUint32(buffer, 1), getUint32(buffer, 5), getUint32(buffer, 9))
    case 0x11:
      return wire._onAllowedFast(getUint32(buffer, 1))
    case 21:
      return wire._onHashRequest(buffer)
    case 22:
      return wire._onHashes(buffer)
    case 23:
      return wire._onHashReject(buffer)
    case 20:
      return wire._onExtended(buffer[1]!, buffer.subarray(2))
    default:
      wire._debug('got unknown message')
      wire.emit('unknownmessage', buffer)
  }
}
