import { hex2arr, arr2hex, base322arr } from 'uint8-util'

import type { MagnetURI, MagnetURIEncodeInput } from './types.js'

// Bound the expanded BEP 53 list even when the link repeats the so parameter.
const MAX_SELECTED_FILES = 1_000_000

function appendSelection(indices: number[], value: string): void {
  for (const part of value.split(',')) {
    const match = /^(\d+)(?:-(\d+))?$/.exec(part)
    if (!match) continue
    const start = Number(match[1])
    const end = Number(match[2] ?? match[1])
    if (!Number.isSafeInteger(end) || end < start) continue
    if (end - start + 1 > MAX_SELECTED_FILES - indices.length) {
      throw new RangeError('Magnet file selection is too large')
    }
    for (let i = start; i <= end; i++) indices.push(i)
  }
}

function encodeSelection(indices: number[]): string {
  const ranges: string[] = []
  for (let i = 0; i < indices.length; i++) {
    const start = indices[i]!
    while (i + 1 < indices.length && indices[i + 1] === indices[i]! + 1) i++
    const end = indices[i]!
    ranges.push(start === end ? String(start) : `${start}-${end}`)
  }
  return ranges.join(',')
}

function decode(uri: string): MagnetURI {
  const result: MagnetURI = {
    announce: [],
    urlList: [],
    peerAddresses: [],
  }

  const data = uri.split('magnet:?')[1]
  const params = data && data.length >= 0 ? data.split('&') : []

  for (const param of params) {
    const keyval = param.split('=')

    if (keyval.length !== 2) continue

    const key = keyval[0]
    const rawVal = keyval[1]
    if (!key || rawVal === undefined) continue

    let val: string | string[] | number | number[] = rawVal

    if (key === 'dn') {
      val = decodeURIComponent(rawVal).replace(/\+/g, ' ')
    } else if (key === 'tr' || key === 'xs' || key === 'as' || key === 'ws' || key === 'x.pe') {
      val = decodeURIComponent(rawVal)
    } else if (key === 'kt') {
      val = decodeURIComponent(rawVal).split('+')
    } else if (key === 'ix') {
      val = Number(rawVal)
    } else if (key === 'so') {
      appendSelection((result.so ??= []), decodeURIComponent(rawVal))
      continue
    }

    const existing = (result as Record<string, unknown>)[key]
    if (existing !== undefined) {
      if (!Array.isArray(existing)) {
        ;(result as Record<string, unknown>)[key] = [existing]
      }

      ;((result as Record<string, unknown>)[key] as (string | number)[]).push(
        val as string & number
      )
    } else {
      ;(result as Record<string, unknown>)[key] = val
    }
  }

  let m: RegExpMatchArray | null
  const xt = result.xt
  if (xt) {
    const xts = Array.isArray(xt) ? xt : [xt]
    for (const xtItem of xts) {
      if ((m = xtItem.match(/^urn:btih:(.{40})/))) {
        result.infoHash = m[1]!.toLowerCase()
      } else if ((m = xtItem.match(/^urn:btih:([A-Za-z2-7]{32})$/))) {
        result.infoHash = arr2hex(base322arr(m[1]!))
      } else if ((m = xtItem.match(/^urn:btmh:1220(.{64})/))) {
        result.infoHashV2 = m[1]!.toLowerCase()
      }
    }
  }

  const xs = result.xs
  if (xs) {
    const xss = Array.isArray(xs) ? xs : [xs]
    for (const xsItem of xss) {
      if ((m = xsItem.match(/^urn:btpk:(.{64})/))) {
        result.publicKey = m[1]!.toLowerCase()
      }
    }
  }

  if (result.infoHash) result.infoHashBuffer = hex2arr(result.infoHash)
  if (result.infoHashV2) result.infoHashV2Buffer = hex2arr(result.infoHashV2)
  if (result.publicKey) result.publicKeyBuffer = hex2arr(result.publicKey)

  if (result.dn) result.name = result.dn
  if (result.kt) result.keywords = result.kt

  if (typeof result.tr === 'string' || Array.isArray(result.tr)) {
    result.announce = result.announce!.concat(result.tr)
  }

  if (typeof result.as === 'string' || Array.isArray(result.as)) {
    result.urlList = result.urlList!.concat(result.as)
  }
  if (typeof result.ws === 'string' || Array.isArray(result.ws)) {
    result.urlList = result.urlList!.concat(result.ws)
  }

  if (typeof result['x.pe'] === 'string' || Array.isArray(result['x.pe'])) {
    result.peerAddresses = result.peerAddresses!.concat(result['x.pe'])
  }

  result.announce = Array.from(new Set(result.announce))
  result.urlList = Array.from(new Set(result.urlList))
  result.peerAddresses = Array.from(new Set(result.peerAddresses))

  return result
}

function encode(obj: MagnetURIEncodeInput): string {
  obj = Object.assign({}, obj) as MagnetURIEncodeInput

  let xts = new Set<string>()
  if (obj.xt && typeof obj.xt === 'string') xts.add(obj.xt)
  if (obj.xt && Array.isArray(obj.xt)) xts = new Set(obj.xt)
  if (obj.infoHashBuffer?.length) xts.add(`urn:btih:${arr2hex(obj.infoHashBuffer)}`)
  if (obj.infoHash) xts.add(`urn:btih:${obj.infoHash}`)
  if (obj.infoHashV2Buffer?.length) {
    const xt = `urn:btmh:1220${arr2hex(obj.infoHashV2Buffer)}`
    xts.add(xt)
    ;(obj as Record<string, unknown>)['xt'] = xt
  }
  if (obj.infoHashV2) xts.add(`urn:btmh:1220${obj.infoHashV2}`)
  const xtsDeduped = Array.from(xts)
  if (xtsDeduped.length === 1) (obj as Record<string, unknown>)['xt'] = xtsDeduped[0]
  if (xtsDeduped.length > 1) (obj as Record<string, unknown>)['xt'] = xtsDeduped

  if (obj.publicKeyBuffer)
    (obj as Record<string, unknown>)['xs'] = `urn:btpk:${arr2hex(obj.publicKeyBuffer)}`
  if (obj.publicKey) (obj as Record<string, unknown>)['xs'] = `urn:btpk:${obj.publicKey}`
  if (obj.name) (obj as Record<string, unknown>)['dn'] = obj.name
  if (obj.keywords) (obj as Record<string, unknown>)['kt'] = obj.keywords
  if (obj.announce) (obj as Record<string, unknown>)['tr'] = obj.announce
  if (obj.urlList) {
    ;(obj as Record<string, unknown>)['ws'] = obj.urlList
    delete (obj as Record<string, unknown>)['as']
  }
  if (obj.peerAddresses) (obj as Record<string, unknown>)['x.pe'] = obj.peerAddresses

  let result = 'magnet:?'
  Object.keys(obj)
    .filter((key) => key.length === 2 || key === 'x.pe')
    .forEach((key, i) => {
      const values = Array.isArray((obj as Record<string, unknown>)[key])
        ? ((obj as Record<string, unknown>)[key] as unknown[])
        : [(obj as Record<string, unknown>)[key]]
      if (key === 'so') {
        if (i > 0) result += '&'
        result += `so=${encodeSelection(values as number[])}`
        return
      }
      values.forEach((val, j) => {
        if ((i > 0 || j > 0) && (key !== 'kt' || j === 0)) result += '&'

        if (key === 'dn') val = encodeURIComponent(val as string).replace(/%20/g, '+')
        if (key === 'tr' || key === 'as' || key === 'ws') {
          val = encodeURIComponent(val as string)
        }
        if (key === 'xs' && typeof val === 'string' && !val.startsWith('urn:btpk:')) {
          val = encodeURIComponent(val)
        }
        if (key === 'kt') val = encodeURIComponent(val as string)

        if (key === 'kt' && j > 0) result += `+${String(val)}`
        else result += `${key}=${String(val)}`
      })
    })

  return result
}

const magnet = { decode, encode }

export { magnet }
export type { MagnetURI, MagnetURIEncodeInput }
