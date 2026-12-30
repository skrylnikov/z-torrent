import { createPublicKey, verify } from 'node:crypto'

import { encodeValue } from './codec.js'

export interface DhtPublication {
  /** Keep this signed revision available by refreshing it hourly. */
  republish?: boolean
  /** Opt into BEP 50 discovery and forwarding for signed DHT values. */
  topic?: boolean
  /** Hexadecimal Ed25519 public key and optional hexadecimal salt. */
  key: string
  salt?: string
  seq: number
  cas?: number
  /** Sign the exact BEP 44 payload outside the native session. */
  sign: (data: Uint8Array) => Uint8Array | Promise<Uint8Array>
}

export function verifyItem(sig: Buffer, data: Buffer, key: Buffer): boolean {
  if (key.length !== 32 || sig.length !== 64) return false
  try {
    const publicKey = createPublicKey({
      format: 'jwk',
      key: { kty: 'OKP', crv: 'Ed25519', x: key.toString('base64url') },
    })
    return verify(null, data, publicKey, sig)
  } catch {
    return false
  }
}

export async function signItem(value: Uint8Array, publication: DhtPublication): Promise<Buffer> {
  const { key, salt = '', seq, cas, sign } = publication
  if (!/^[a-f0-9]{64}$/i.test(key) || !/^(?:[a-f0-9]{2}){0,64}$/i.test(salt))
    throw new Error('Invalid public key or salt')
  if (
    !Number.isSafeInteger(seq) ||
    seq < 0 ||
    (cas !== undefined && (!Number.isSafeInteger(cas) || cas < 0))
  )
    throw new Error('Invalid sequence or CAS')
  if (value.length > 1000) throw new Error('Value too large')
  const prefix = salt ? [Buffer.from(`4:salt${salt.length / 2}:`), Buffer.from(salt, 'hex')] : []
  const data = Buffer.concat([...prefix, Buffer.from(`3:seqi${seq}e1:v`), value])
  const sig = Buffer.from(await sign(Buffer.from(data)))
  if (!verifyItem(sig, data, Buffer.from(key, 'hex')))
    throw new Error('Invalid publication signature')
  return sig
}

export function updateValue(hash: string): Buffer {
  if (!/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(hash))
    throw new Error('Expected a 20-byte or 32-byte info hash')
  return encodeValue({ ih: Buffer.from(hash, 'hex') })
}

export function updateMagnet(publication: DhtPublication): string {
  return (
    'magnet:?xs=urn:btpk:' + publication.key + (publication.salt ? '&s=' + publication.salt : '')
  )
}
