import type { EventEmitter } from 'node:events'
import { createRequire } from 'node:module'

import type { Peer } from '@z-torrent/core'

export type IncomingConnection = Parameters<typeof Peer.createUTPIncomingPeer>[0]
export interface UtpServer extends EventEmitter {
  listen(port: number): void
  connect(port: number, host: string): IncomingConnection
  close(cb: () => void): void
  connections?: IncomingConnection[]
  firewall(enabled: boolean): void
  setSendBufferSize(size: number): void
  setRecvBufferSize(size: number): void
  unref(): void
}

interface UtpModule {
  createServer(): UtpServer
  connect(port: number, host: string): IncomingConnection
}

function loadUtp(): UtpModule | null {
  try {
    const binding: unknown = createRequire(import.meta.url)('utp-native')
    if (
      binding &&
      (typeof binding === 'object' || typeof binding === 'function') &&
      'createServer' in binding &&
      typeof binding.createServer === 'function' &&
      'connect' in binding &&
      typeof binding.connect === 'function'
    )
      return binding as UtpModule
  } catch (err) {
    console.warn('Z-Torrent: uTP not supported', err)
  }
  return null
}

export default loadUtp()
