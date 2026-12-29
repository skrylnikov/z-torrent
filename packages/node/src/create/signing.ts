import { createPrivateKey, sign, X509Certificate } from 'node:crypto'
import { readFile } from 'node:fs/promises'

import bencode from 'bencode'

/** Local BEP 35 publisher credentials. Only the public certificate is embedded. */
export interface Publisher {
  id: string
  certificatePath: string
  privateKeyPath: string
  updateUrl?: string
}

export async function signTorrent(
  torrent: Record<string, unknown>,
  publisher: Publisher
): Promise<void> {
  const { id, certificatePath, privateKeyPath, updateUrl } = publisher
  if (
    id.length > 253 ||
    !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$/i.test(id)
  )
    throw new Error('Expected a reverse-DNS publisher ID, e.g. org.example')
  const info = torrent['info'] as Record<string, unknown>
  if ('originator' in info || 'update-url' in info)
    throw new Error('Set originator and update URL through the signing options')
  if (updateUrl !== undefined) {
    const url = new URL(updateUrl)
    if (
      !['https:', 'http:'].includes(url.protocol) ||
      url.username ||
      url.password ||
      url.hash ||
      url.searchParams.has('info_hash') ||
      url.href.length > 2048 ||
      url.port === '0'
    )
      throw new Error('Invalid publisher update URL')
    if (!info['pieces']) throw new Error('BEP 39 updates require a v1 or hybrid torrent')
    info['update-url'] = url.href
  }
  const cert = new X509Certificate(await readFile(certificatePath))
  const bits = cert.publicKey.asymmetricKeyDetails?.modulusLength ?? 0
  if (
    cert.publicKey.asymmetricKeyType !== 'rsa' ||
    bits < 2048 ||
    bits > 8192 ||
    cert.raw.length > 16384 ||
    Date.now() < cert.validFromDate.getTime() ||
    Date.now() > cert.validToDate.getTime()
  )
    throw new Error('Expected a current RSA certificate with a 2048–8192 bit key')
  const pem = await readFile(privateKeyPath)
  try {
    const key = createPrivateKey(pem)
    if (!cert.checkPrivateKey(key)) throw new Error('Publisher key does not match certificate')
    info['originator'] = cert.raw
    const signature = sign('sha256', bencode.encode(info), key)
    torrent['signatures'] = { [id]: { certificate: cert.raw, signature } }
  } finally {
    pem.fill(0)
  }
}
