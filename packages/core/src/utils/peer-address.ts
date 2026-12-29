import ipaddr from 'ipaddr.js'

/** Public unicast address bytes, normalizing IPv4-mapped IPv6. */
export function publicAddress(host: unknown): number[] | undefined {
  if (typeof host !== 'string' || host.length > 45 || !ipaddr.isValid(host)) return undefined
  const ip = ipaddr.process(host)
  if (ip.range() !== 'unicast') return undefined
  const bytes = ip.toByteArray()
  if (bytes.length === 16 && (bytes[0]! & 0xe0) !== 0x20) return undefined
  return bytes
}

/** CRC32C over consecutive byte sequences for BEP 40 and BEP 42. */
export function crc32c(...parts: readonly number[][]): number {
  let crc = -1
  for (const bytes of parts) {
    for (const byte of bytes) {
      crc ^= byte
      for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0x82f63b78 : 0)
    }
  }
  return ~crc >>> 0
}
