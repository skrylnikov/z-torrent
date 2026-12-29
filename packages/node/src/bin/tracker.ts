#!/usr/bin/env node

import { parseArgs } from 'node:util'

import { Server } from '../tracker/server.js'
import VERSION from '../version.js'
import { cliArgs, integerOption } from './args.js'

const options = {
  help: { type: 'boolean', short: 'h' },
  port: { type: 'string', short: 'p', default: '8000' },
  quiet: { type: 'boolean', short: 'q' },
  silent: { type: 'boolean', short: 's' },
  version: { type: 'boolean', short: 'v' },
  http: { type: 'boolean' },
  udp: { type: 'boolean' },
  ws: { type: 'boolean' },
  stats: { type: 'boolean', default: true },
  'trust-proxy': { type: 'boolean' },
  interval: { type: 'string' },
  'http-hostname': { type: 'string' },
  'udp-hostname': { type: 'string' },
  'udp6-hostname': { type: 'string' },
} as const
const { values: argv } = parseArgs({ args: cliArgs(options), options, allowNegative: true })

if (argv.version) {
  console.log(VERSION)
  process.exit(0)
}

if (argv.help) {
  console.log(`bittorrent-tracker - Start a bittorrent tracker server

Usage:
  bittorrent-tracker [OPTIONS]

If no --http, --udp, or --ws option is supplied, all tracker types will be started.

Options:
  -p, --port [number]           change the port [default: 8000]
        --http-hostname [string]  change the http server hostname [default: '::']
        --udp-hostname [string]   change the udp hostname [default: '0.0.0.0']
        --udp6-hostname [string]  change the udp6 hostname [default: '::']
        --trust-proxy             trust 'x-forwarded-for' header from reverse proxy
        --interval                client announce interval (ms) [default: 600000]
        --http                    enable http server
        --udp                     enable udp server
        --ws                      enable websocket server
        --no-stats                disable web-based statistics
  -q, --quiet                   only show error output
  -s, --silent                  show no output
  -v, --version                 print the current version`)
  process.exit(0)
}

const port = integerOption('port', argv.port, 0, 65535)
const quiet = argv.silent || argv.quiet
const all = !argv.http && !argv.udp && !argv.ws
const http = all || !!argv.http
const server = new Server({
  http,
  ...(argv.interval !== undefined ? { interval: integerOption('interval', argv.interval, 0) } : {}),
  stats: argv.stats,
  trustProxy: !!argv['trust-proxy'],
  udp: all || !!argv.udp,
  ws: all || !!argv.ws,
})

server.on('error', (err: Error) => {
  if (!argv.silent) console.error(`${new Date().toISOString()} ERROR: ${err.message}`)
})
server.on('warning', (err: Error) => {
  if (!quiet) console.log(`${new Date().toISOString()} WARNING: ${err.message}`)
})
server.on('update', (addr) => {
  if (!quiet) console.log(`${new Date().toISOString()} update: ${addr}`)
})
server.on('complete', (addr) => {
  if (!quiet) console.log(`${new Date().toISOString()} complete: ${addr}`)
})
server.on('start', (addr) => {
  if (!quiet) console.log(`${new Date().toISOString()} start: ${addr}`)
})
server.on('stop', (addr) => {
  if (!quiet) console.log(`${new Date().toISOString()} stop: ${addr}`)
})

const hostname = {
  http: argv['http-hostname'],
  udp: argv['udp-hostname'],
  udp6: argv['udp6-hostname'],
}

function urlHost(address: string): string {
  if (address === '::') return 'localhost'
  return address.includes(':') ? `[${address}]` : address
}

server.listen(port, hostname, () => {
  const address = server.http?.address()
  const httpAddr = typeof address === 'object' ? address : null
  if (httpAddr && http && !quiet) {
    const httpHost = urlHost(httpAddr.address)
    const httpPort = httpAddr.port
    console.log(`${new Date().toISOString()} HTTP tracker: http://${httpHost}:${httpPort}/announce`)
  }
  if (server.udp && !quiet) {
    const udpAddr = server.udp.address()
    const udpHost = udpAddr.address
    const udpPort = udpAddr.port
    console.log(`${new Date().toISOString()} UDP tracker: udp://${udpHost}:${udpPort}`)
  }
  if (server.udp6 && !quiet) {
    const udp6Addr = server.udp6.address()
    const udp6Host = urlHost(udp6Addr.address)
    const udp6Port = udp6Addr.port
    console.log(`${new Date().toISOString()} UDP6 tracker: udp://${udp6Host}:${udp6Port}`)
  }
  if (server.ws && httpAddr && !quiet) {
    const wsAddr = httpAddr
    const wsHost = urlHost(wsAddr.address)
    const wsPort = wsAddr.port
    console.log(`${new Date().toISOString()} WebSocket tracker: ws://${wsHost}:${wsPort}`)
  }
  if (httpAddr && argv.stats && !quiet) {
    const statsAddr = httpAddr
    const statsHost = urlHost(statsAddr.address)
    const statsPort = statsAddr.port
    console.log(`${new Date().toISOString()} Tracker stats: http://${statsHost}:${statsPort}/stats`)
  }
})
