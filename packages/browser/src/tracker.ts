import Peer from '@thaunknown/simple-peer/lite.js'

import { createTrackerClient } from '@z-torrent/core/tracker'

/** WebSocket-only tracker client. */
export const Client = createTrackerClient(null, null, Peer)
export type Client = InstanceType<typeof Client>
export type { AnnounceOptions, ScrapeOptions, ScrapeResponse } from '@z-torrent/core/tracker'
export { getAvailability, type Availability } from '@z-torrent/core/tracker'
