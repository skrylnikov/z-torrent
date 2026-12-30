import { arr2hex } from 'uint8-util'

import type { TrackerAnnounceOpts } from '../client-types.js'
import type { Discovery, DiscoveryOptions } from '../interfaces.js'
import type { Torrent } from './torrent.js'

const USER_AGENT = 'Z-Torrent/2.8.5 (https://github.com/webtorrent/webtorrent)'

export class TorrentDiscovery {
  #order?: string[]
  #index = 0
  #failures = 0
  #trackerCount = 0

  start(torrent: Torrent, getAnnounceOpts?: () => Record<string, unknown>): Discovery {
    let trackerOpts: DiscoveryOptions['tracker'] = torrent.client.tracker
    const ctr = torrent.client.tracker === true ? {} : torrent.client.tracker
    if (ctr && typeof ctr === 'object') {
      const { peerPool, platform } = torrent.client
      trackerOpts = Object.assign({}, ctr, {
        library:
          torrent.private || torrent.version === 'hybrid'
            ? false
            : platform.isBrowser
              ? ctr.library
              : ctr.library !== false,
        canSeed: () => !torrent.private && torrent.canSeed,
        utp: torrent.client.utp,
        uploadBps: Math.max(0, torrent.client.throttleGroups?.up.rate ?? 0),
        connections: () => (peerPool ? peerPool.limit - peerPool.free : 0),
        dnsPreferences: !torrent.private && ctr.dnsPreferences === true,
        getAnnounceOpts: (): TrackerAnnounceOpts => {
          if (torrent.destroyed) return {}

          const downloaded = torrent.downloaded
          const opts: TrackerAnnounceOpts = {
            uploaded: torrent.uploaded,
            downloaded,
            // A magnet without metadata must still request peers.
            left: Math.max(torrent.length - downloaded, torrent.isSeeder ? 0 : 1),
          }
          if (ctr.getAnnounceOpts) {
            Object.assign(opts, ctr.getAnnounceOpts())
          }
          if (getAnnounceOpts) {
            Object.assign(opts, getAnnounceOpts())
          }
          if (torrent.partialSeed) opts.event = 'paused'
          return opts
        },
      })
    }

    const v2Trunc =
      torrent.version === 'hybrid' &&
      torrent.infoHashV2Buffer &&
      torrent.infoHashV2Buffer.length === 32
        ? arr2hex(torrent.infoHashV2Buffer.subarray(0, 20))
        : undefined

    const urls = torrent.announce ?? []
    const tiers = torrent.announceList
    const mixed =
      urls.some((url) => /^wss?:/i.test(url)) && urls.some((url) => !/^wss?:/i.test(url))
    const rotate =
      torrent.private || (tiers?.length && (!mixed || torrent.client.platform.isBrowser))
    if (rotate && !this.#order) {
      const remaining = new Set(urls)
      const ordered: string[] = []
      for (const tier of tiers ?? []) {
        const members = tier.filter((url) => remaining.delete(url))
        for (let i = members.length - 1; i > 0; i--) {
          const j = Math.floor(Math.random() * (i + 1))
          const tmp = members[i]!
          members[i] = members[j]!
          members[j] = tmp
        }
        for (const url of members) ordered.push(url)
      }
      for (const url of remaining) ordered.push(url)
      this.#order = torrent.client.platform.isBrowser
        ? ordered.filter((url) => /^wss?:\/\//i.test(url))
        : ordered
    }
    const trackers = this.#order?.slice(this.#index, this.#index + 1) ?? torrent.announce
    const discovery = torrent.client.platform.createDiscovery({
      infoHash: torrent.infoHash,
      ...(v2Trunc ? { infoHashV2Truncated: v2Trunc } : {}),
      ...(trackers ? { announce: trackers } : {}),
      peerId: torrent.client.peerId,
      dht: torrent.private ? false : (torrent.client.dht ?? false),
      ...(trackerOpts !== undefined ? { tracker: trackerOpts } : {}),
      port: torrent.client.torrentPort,
      isSeed: () => torrent.isSeeder,
      userAgent: USER_AGENT,
      ...(torrent.private || torrent.client.lsd !== undefined
        ? { lsd: !torrent.private && torrent.client.lsd === true }
        : {}),
    })

    this.#trackerCount = this.#order?.length ?? 0
    return discovery
  }

  advance(): boolean {
    if (this.#trackerCount < 2) return false
    // Let the last tracker's retry timer pace the next pass.
    if (++this.#failures >= this.#trackerCount) {
      this.#failures = 0
      return false
    }
    this.#index = (this.#index + 1) % this.#trackerCount
    return true
  }

  announced(): void {
    this.#failures = 0
  }
}
