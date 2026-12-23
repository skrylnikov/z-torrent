/**
 * Browser-only peer discovery — WebSocket trackers only.
 * No DHT, LSD, HTTP or UDP trackers (Node.js-only).
 */

import { Client } from '@z-torrent/tracker/client'
import type { Discovery, DiscoveryOptions } from '@z-torrent/core'

function isWebSocketUrl(url: string): boolean {
  try {
    const parsed = new URL(url)
    return parsed.protocol === 'ws:' || parsed.protocol === 'wss:'
  } catch {
    return false
  }
}

export class BrowserDiscovery implements Discovery {
  #listeners: Record<string, Array<(...args: unknown[]) => void>> = {}
  #trackers: InstanceType<typeof Client>[] = []
  destroyed = false

  constructor(opts: DiscoveryOptions) {
    if (opts.tracker === false) return
    const wsAnnounce = (opts.announce || []).filter(isWebSocketUrl)
    if (wsAnnounce.length === 0) {
      console.warn(
        '[z-torrent] No WebSocket trackers (wss://) in announce list — P2P discovery disabled. announce=',
        opts.announce
      )
      return
    }
    const trackerOpts = (opts.tracker || {}) as Record<string, unknown>
    for (const infoHash of [opts.infoHash, opts.infoHashV2Truncated]) {
      if (!infoHash) continue
      const tracker = new Client({
        infoHash,
        peerId: opts.peerId,
        port: opts.port,
        announce: wsAnnounce,
        getAnnounceOpts: trackerOpts.getAnnounceOpts as (() => Record<string, unknown>) | undefined,
        rtcConfig: trackerOpts.rtcConfig as ConstructorParameters<typeof RTCPeerConnection>[0],
        wrtc: trackerOpts.wrtc as unknown | (() => unknown) | undefined,
        userAgent: opts.userAgent,
      })
      tracker.on('trackerError', (err: Error) => this.#emit('trackerError', err))
      tracker.on('warning', (err: Error) => this.#emit('warning', err))
      tracker.on('error', (err: Error) => this.#emit('error', err))
      tracker.on('peer', (peer: string) =>
        this.#emit('peer', peer, 'tracker', infoHash !== opts.infoHash)
      )
      tracker.on('update', () => this.#emit('trackerAnnounce'))
      tracker.setInterval(opts.intervalMs ?? 15 * 60 * 1000)
      this.#trackers.push(tracker)
      tracker.start()
    }
  }

  on(event: string, fn: (...args: unknown[]) => void): void {
    ;(this.#listeners[event] ??= []).push(fn)
  }

  removeListener(event: string, fn: (...args: unknown[]) => void): void {
    const arr = this.#listeners[event]
    if (arr) {
      const i = arr.indexOf(fn)
      if (i >= 0) arr.splice(i, 1)
    }
  }

  #emit(event: string, ...args: unknown[]): void {
    for (const fn of this.#listeners[event] ?? []) fn(...args)
  }

  complete(opts?: object): void {
    for (const tracker of this.#trackers) tracker.complete(opts)
  }

  destroy(): void {
    if (this.destroyed) return
    this.destroyed = true
    for (const tracker of this.#trackers) tracker.destroy()
    this.#trackers = []
  }
}
