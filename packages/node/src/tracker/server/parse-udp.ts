import type { RemoteInfo } from 'dgram'

import { equal } from 'uint8-util'

import * as common from '@z-torrent/core/tracker/common'

interface ParsedParams {
  connectionId: Uint8Array
  action: number
  transactionId: number
  type: 'udp'
  info_hash?: string | string[]
  peer_id?: string
  downloaded?: number
  left?: number
  uploaded?: number
  event?: string | undefined
  ip?: string | undefined
  key?: number
  numwant?: number
  port?: number | undefined
  addr?: string | undefined
  urlData?: string
  compact?: number
}

export function parseUdpRequest(msg: Uint8Array | Buffer, rinfo: RemoteInfo): ParsedParams {
  if (msg.length < 16) throw new Error('received packet is too short')

  const bufferMsg = Buffer.isBuffer(msg) ? msg : Buffer.from(msg)
  const params: ParsedParams = {
    connectionId: bufferMsg.slice(0, 8),
    action: bufferMsg.readUInt32BE(8),
    transactionId: bufferMsg.readUInt32BE(12),
    type: 'udp',
  }

  if (!equal(common.CONNECTION_ID, params.connectionId)) {
    throw new Error('received packet with invalid connection id')
  }

  if (params.action === common.ACTIONS.CONNECT) {
    // No further params
  } else if (params.action === common.ACTIONS.ANNOUNCE) {
    params.info_hash = bufferMsg.slice(16, 36).toString('hex')
    params.peer_id = bufferMsg.slice(36, 56).toString('hex')
    params.downloaded = Number(bufferMsg.readBigUInt64BE(56))
    params.left = Number(bufferMsg.readBigUInt64BE(64))
    params.uploaded = Number(bufferMsg.readBigUInt64BE(72))

    params.event = common.EVENT_IDS[bufferMsg.readUInt32BE(80)]
    if (!params.event) throw new Error('invalid event')

    const ip = bufferMsg.readUInt32BE(84)
    params.ip = ip && rinfo.family === 'IPv4' ? bufferMsg.subarray(84, 88).join('.') : rinfo.address

    params.key = bufferMsg.readUInt32BE(88)

    params.numwant = Math.min(
      bufferMsg.readUInt32BE(92) || common.DEFAULT_ANNOUNCE_PEERS,
      common.MAX_ANNOUNCE_PEERS
    )

    params.port = bufferMsg.readUInt16BE(96) || rinfo.port
    params.addr =
      rinfo.family === 'IPv6' ? `[${params.ip}]:${params.port}` : `${params.ip}:${params.port}`
    params.compact = 1
    const chunks: Uint8Array[] = []
    for (let i = 98; i < msg.length;) {
      const type = msg[i++]
      if (type === 0) break
      if (type === 1) continue
      const length = msg[i++]
      if (length === undefined || i + length > msg.length) throw new Error('Invalid UDP option')
      if (type === 2) chunks.push(msg.subarray(i, i + length))
      i += length
    }
    if (chunks.length) params.urlData = Buffer.concat(chunks).toString('utf8')
  } else if (params.action === common.ACTIONS.SCRAPE) {
    if ((bufferMsg.length - 16) % 20 !== 0) throw new Error('invalid scrape message')
    params.info_hash = []
    for (let i = 0, len = (bufferMsg.length - 16) / 20; i < len; i += 1) {
      const infoHash = bufferMsg.slice(16 + i * 20, 36 + i * 20).toString('hex')
      ;(params.info_hash as string[]).push(infoHash)
    }
  } else {
    throw new Error(`Invalid action in UDP packet: ${params.action}`)
  }

  return params
}
