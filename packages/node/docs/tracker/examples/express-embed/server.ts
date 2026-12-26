#!/usr/bin/env node

import { Server } from '../../../../dist/tracker.js'
import express from 'express'
const app = express()

// https://wiki.theory.org/BitTorrentSpecification#peer_id
const whitelist: Record<string, boolean> = {
  UT: true, // uTorrent
}

const server = new Server({
  http: false, // we do our own
  udp: false, // not interested
  ws: false, // not interested
  filter(_infoHash: string, params: { peer_id: string }, cb: (error?: Error) => void): void {
    // black/whitelist for disallowing/allowing specific clients [default=allow all]
    // this example only allows the uTorrent client
    const client = Buffer.from(params.peer_id, 'hex').toString('ascii', 1, 3)
    cb(whitelist[client] ? undefined : new Error('Unsupported client'))
  },
})

const onHttpRequest = server.onHttpRequest.bind(server)
app.get('/announce', (req, res) => onHttpRequest(req, res))
app.get('/scrape', (req, res) => onHttpRequest(req, res))

app.listen(8080)
