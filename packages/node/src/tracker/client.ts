import type { Agent } from 'node:http'

import WebSocket from 'ws'

import { createTrackerClient, type PeerConstructor } from '@z-torrent/core/tracker'

import { trackerPreferences } from './client/dns-preferences.js'
import { HTTPTracker } from './client/http-tracker.js'
import { UDPTracker } from './client/udp-tracker.js'

let Peer: PeerConstructor | null = null
try {
  Peer = (await import('@thaunknown/simple-peer/lite.js')).default
} catch (error) {
  const err = error as NodeJS.ErrnoException
  if (err.code !== 'ERR_MODULE_NOT_FOUND' || !err.message.includes("'@thaunknown/simple-peer'")) {
    process.emitWarning(`Z-Torrent: WebRTC unavailable: ${err.message}`)
  }
}

export const WEBRTC_SUPPORT = Peer?.WEBRTC_SUPPORT ?? false
export const Client = createTrackerClient(
  HTTPTracker,
  UDPTracker,
  Peer,
  (url, agent, localAddress) => {
    const socket = Object.assign(
      new WebSocket(url, { agent: agent as Agent | undefined, localAddress }),
      { sessionV1: false }
    )
    socket.once('upgrade', (response) => {
      socket.sessionV1 = response.headers['x-ztorrent-session'] === '1'
    })
    return socket
  },
  trackerPreferences
)
export type Client = InstanceType<typeof Client>

export type { AnnounceOptions, ScrapeOptions, ScrapeResponse } from '@z-torrent/core/tracker'
export { getAvailability, type Availability } from '@z-torrent/core/tracker'
