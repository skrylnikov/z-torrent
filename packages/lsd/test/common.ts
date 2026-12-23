import crypto from 'crypto'

export function randomPort(): number {
  return crypto.randomInt(1, 65536)
}

export function randomId(): Buffer {
  return crypto.randomBytes(20)
}

export function randomHash(): Buffer {
  return crypto.randomBytes(20)
}
