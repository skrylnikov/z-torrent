/** Parse a BEP 46 publisher magnet, rejecting ambiguous or malformed sources. */
export function parseUpdateSource(uri: string): { key: string; salt: string } | null {
  if (!uri.startsWith('magnet:?')) return null
  const params = new URLSearchParams(uri.slice(8).split('#', 1)[0])
  const keys = params.getAll('xs').filter((value) => value.startsWith('urn:btpk:'))
  if (!keys.length) return null
  const salts = params.getAll('s')
  const key = keys[0]!.slice(9)
  const salt = salts[0] ?? ''
  if (
    params.has('xt') ||
    keys.length !== 1 ||
    !/^[a-f0-9]{64}$/i.test(key) ||
    salts.length > 1 ||
    !/^(?:[0-9a-f]{2}){0,64}$/i.test(salt)
  )
    throw new Error('Invalid or ambiguous BEP 46 source')
  return { key: key.toLowerCase(), salt: salt.toLowerCase() }
}
