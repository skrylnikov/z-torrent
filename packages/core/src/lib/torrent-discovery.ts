import { arr2hex } from 'uint8-util'

import type { TrackerAnnounceOpts } from '../client-types.js'
import type { Discovery, DiscoveryOptions } from '../interfaces.js'
import type { Torrent } from './torrent.js'

const USER_AGENT = 'Z-Torrent/2.8.5 (https://github.com/webtorrent/webtorrent)'

export class TorrentDiscovery {
  #index = 0
  #failures = 0
  #trackerCount = 0

  start(torrent: Torrent, getAnnounceOpts?: () => Record<string, unknown>): Discovery {
    let trackerOpts: DiscoveryOptions['tracker'] = torrent.client.tracker
    const ctr = torrent.client.tracker
    if (ctr && typeof ctr === 'object') {
      trackerOpts = Object.assign({}, ctr, {
        getAnnounceOpts: (): TrackerAnnounceOpts => {
          if (torrent.destroyed) return {}

          const opts: TrackerAnnounceOpts = {
            uploaded: torrent.uploaded,
            downloaded: torrent.downloaded,
            left: Math.max(torrent.length - torrent.downloaded, 0),
          }
          if (ctr.getAnnounceOpts) {
            Object.assign(opts, ctr.getAnnounceOpts())
          }
          if (getAnnounceOpts) {
            Object.assign(opts, getAnnounceOpts())
          }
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

    const trackers =
      torrent.private && torrent.client.platform.isBrowser
        ? torrent.announce?.filter((url) => /^wss?:\/\//i.test(url))
        : torrent.announce
    const discovery = torrent.client.platform.createDiscovery({
      infoHash: torrent.infoHash,
      ...(v2Trunc ? { infoHashV2Truncated: v2Trunc } : {}),
      ...(trackers
        ? { announce: torrent.private ? trackers.slice(this.#index, this.#index + 1) : trackers }
        : {}),
      peerId: torrent.client.peerId,
      dht: torrent.private ? false : (torrent.client.dht ?? false),
      ...(trackerOpts !== undefined ? { tracker: trackerOpts } : {}),
      port: torrent.client.torrentPort,
      userAgent: USER_AGENT,
      ...(torrent.private || torrent.client.lsd !== undefined
        ? { lsd: !torrent.private && torrent.client.lsd === true }
        : {}),
    })

    this.#trackerCount = torrent.private ? (trackers?.length ?? 0) : 0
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
