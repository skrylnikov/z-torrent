import 'reflect-metadata'
import { KeyUsageFlags, KeyUsagesExtension, X509Certificate } from '@peculiar/x509'
import bencode from 'bencode'

import { tr } from '../../language.js'

export async function createSignedTorrent(
  file: File,
  certificateFile: File,
  keyFile: File,
  id: string,
  update: string,
  progress: (percent: number) => void
): Promise<Blob> {
  if (
    id.length > 253 ||
    !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$/i.test(id)
  )
    throw new Error(tr('Укажите ID вида org.example', 'Expected a publisher ID like org.example'))
  const url = update ? new URL(update) : null
  if (
    url &&
    (!['https:', 'http:'].includes(url.protocol) ||
      url.username ||
      url.password ||
      url.href.includes('#') ||
      url.searchParams.has('info_hash') ||
      url.port === '0' ||
      new TextEncoder().encode(url.href).length > 2048)
  )
    throw new Error(tr('Некорректный URL обновлений', 'Invalid update URL'))
  if (keyFile.size > 32768 || certificateFile.size > 32768)
    throw new Error(tr('Слишком большой ключ или сертификат', 'Key or certificate too large'))
  const cert = new X509Certificate(await certificateFile.arrayBuffer())
  const usage = cert.getExtension(KeyUsagesExtension)
  if (
    cert.rawData.byteLength > 16384 ||
    Date.now() < cert.notBefore.getTime() ||
    Date.now() > cert.notAfter.getTime() ||
    (usage && !(usage.usages & KeyUsageFlags.digitalSignature))
  )
    throw new Error(tr('Сертификат не подходит для подписи', 'Invalid signing certificate'))
  const algorithm = { name: 'RSASSA-PKCS1-v1_5', hash: 'SHA-256' }
  const pub = await crypto.subtle.importKey('spki', cert.publicKey.rawData, algorithm, false, [
    'verify',
  ])
  const bits = (pub.algorithm as RsaHashedKeyAlgorithm).modulusLength
  if (bits < 2048 || bits > 8192)
    throw new Error(tr('Нужен ключ RSA 2048–8192 бит', 'Expected a 2048–8192 bit RSA key'))
  const pem = await keyFile.text()
  if (file.size === keyFile.size && (await file.text()) === pem)
    throw new Error(tr('Нельзя раздавать закрытый ключ', 'Cannot share the private key'))
  const body = /^-----BEGIN PRIVATE KEY-----([a-z0-9+/=\s]+)-----END PRIVATE KEY-----$/i.exec(
    pem.trim()
  )?.[1]
  if (!body)
    throw new Error(tr('Нужен ключ PKCS#8 без пароля', 'Expected an unencrypted PKCS#8 key'))
  const der = Uint8Array.from(atob(body), (c) => c.charCodeAt(0))
  const key = await crypto.subtle
    .importKey('pkcs8', der, algorithm, false, ['sign'])
    .finally(() => der.fill(0))
  const sign = async (data: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> => {
    const signature = new Uint8Array(await crypto.subtle.sign(algorithm, key, data))
    if (!(await crypto.subtle.verify(algorithm, pub, signature, data)))
      throw new Error(tr('Ключ не соответствует сертификату', 'Key does not match certificate'))
    return signature
  }
  await sign(new TextEncoder().encode('Z-Torrent certificate check'))
  const pieceLength = 256 << 10
  const count = Math.ceil(file.size / pieceLength)
  if (!count || count * 20 > 63 << 20)
    throw new Error(tr('Файл пуст или слишком велик', 'File is empty or too large'))
  const pieces = new Uint8Array(count * 20)
  for (let i = 0; i < count; i++) {
    const bytes = await file.slice(i * pieceLength, (i + 1) * pieceLength).arrayBuffer()
    pieces.set(new Uint8Array(await crypto.subtle.digest('SHA-1', bytes)), i * 20)
    if (i % 32 === 0) progress(Math.floor(((i + 1) * 100) / count))
  }
  const certificate = new Uint8Array(cert.rawData)
  const info = {
    name: file.name,
    length: file.size,
    'piece length': pieceLength,
    pieces,
    originator: certificate,
    ...(url && { 'update-url': url.href }),
  }
  const bytes = new Uint8Array(bencode.encode(info))
  const signature = await sign(bytes)
  return new Blob(
    [new Uint8Array(bencode.encode({ info, signatures: { [id]: { certificate, signature } } }))],
    { type: 'application/x-bittorrent' }
  )
}
