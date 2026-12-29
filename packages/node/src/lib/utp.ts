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
  // The native libuv binding can abort Bun before a JS exception can be caught.
  if (process.versions['bun']) return null
  const require = createRequire(import.meta.url)
  let entry: string
  try {
    entry = require.resolve('utp-native')
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'MODULE_NOT_FOUND') return null
    throw error
  }
  try {
    const binding: unknown = require(entry)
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
