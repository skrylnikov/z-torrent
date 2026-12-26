import Peer from '@thaunknown/simple-peer/lite.js'

import { createTrackerClient } from '@z-torrent/core/tracker'

import { HTTPTracker } from './client/http-tracker.js'
import { UDPTracker } from './client/udp-tracker.js'

export const Client = createTrackerClient(HTTPTracker, UDPTracker, Peer)
export type Client = InstanceType<typeof Client>

export type { AnnounceOptions, ScrapeOptions, ScrapeResponse } from '@z-torrent/core/tracker'
