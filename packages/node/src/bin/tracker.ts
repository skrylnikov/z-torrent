#!/usr/bin/env node

import minimist from 'minimist'
import { Server } from '../tracker/server.js'

import VERSION from '../version.js'

const argv: Record<string, unknown> = minimist(process.argv.slice(2), {
  alias: {
    h: 'help',
    p: 'port',
    q: 'quiet',
    s: 'silent',
    v: 'version',
  },
  boolean: ['help', 'http', 'quiet', 'silent', 'trust-proxy', 'udp', 'version', 'ws', 'stats'],
  string: ['http-hostname', 'udp-hostname', 'udp6-hostname'],
  default: {
    port: 8000,
    stats: true,
  },
})

if (argv['version']) {
  console.log(VERSION)
  process.exit(0)
}

if (argv['help']) {
  console.log(
    (() => {
      /*

bittorrent-tracker - Start a bittorrent tracker server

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
        --stats                   enable web-based statistics (default: true)
  -q, --quiet                   only show error output
  -s, --silent                  show no output
  -v, --version                 print the current version

*/
    })
      .toString()
      .split(/\n/)
      .slice(2, -2)
      .join('\n')
  )
  process.exit(0)
}

if (argv['silent']) argv['quiet'] = true

const allFalsy = !argv['http'] && !argv['udp'] && !argv['ws']

argv['http'] = allFalsy || argv['http']
argv['udp'] = allFalsy || argv['udp']
argv['ws'] = allFalsy || argv['ws']

const server = new Server({
  http: Boolean(argv['http']),
  ...(typeof argv['interval'] === 'number' ? { interval: argv['interval'] } : {}),
  stats: Boolean(argv['stats']),
  trustProxy: Boolean(argv['trust-proxy']),
  udp: Boolean(argv['udp']),
  ws: Boolean(argv['ws']),
})

server.on('error', (err: Error) => {
  if (!argv['silent']) console.error(`${new Date().toISOString()} ERROR: ${err.message}`)
})
server.on('warning', (err: Error) => {
  if (!argv['quiet']) console.log(`${new Date().toISOString()} WARNING: ${err.message}`)
})
server.on('update', (addr) => {
  if (!argv['quiet']) console.log(`${new Date().toISOString()} update: ${addr}`)
})
server.on('complete', (addr) => {
  if (!argv['quiet']) console.log(`${new Date().toISOString()} complete: ${addr}`)
})
server.on('start', (addr) => {
  if (!argv['quiet']) console.log(`${new Date().toISOString()} start: ${addr}`)
})
server.on('stop', (addr) => {
  if (!argv['quiet']) console.log(`${new Date().toISOString()} stop: ${addr}`)
})

function hostnameOption(key: string): string | undefined {
  const value = argv[key]
  if (value !== undefined && typeof value !== 'string') throw new Error('Invalid --' + key)
  return value
}

const hostname = {
  http: hostnameOption('http-hostname'),
  udp: hostnameOption('udp-hostname'),
  udp6: hostnameOption('udp6-hostname'),
}

if (
  typeof argv['port'] !== 'number' ||
  !Number.isInteger(argv['port']) ||
  argv['port'] < 0 ||
  argv['port'] > 65535
)
  throw new Error('Invalid --port')
server.listen(argv['port'], hostname, () => {
  const address = server.http?.address()
  const httpAddr = typeof address === 'object' ? address : null
  if (httpAddr && argv['http'] && !argv['quiet']) {
    const httpHost = httpAddr.address !== '::' ? httpAddr.address : 'localhost'
    const httpPort = httpAddr.port
    console.log(`${new Date().toISOString()} HTTP tracker: http://${httpHost}:${httpPort}/announce`)
  }
  if (server.udp && !argv['quiet']) {
    const udpAddr = server.udp.address()
    const udpHost = udpAddr.address
    const udpPort = udpAddr.port
    console.log(`${new Date().toISOString()} UDP tracker: udp://${udpHost}:${udpPort}`)
  }
  if (server.udp6 && !argv['quiet']) {
    const udp6Addr = server.udp6.address()
    const udp6Host = udp6Addr.address !== '::' ? udp6Addr.address : 'localhost'
    const udp6Port = udp6Addr.port
    console.log(`${new Date().toISOString()} UDP6 tracker: udp://${udp6Host}:${udp6Port}`)
  }
  if (server.ws && httpAddr && !argv['quiet']) {
    const wsAddr = httpAddr
    const wsHost = wsAddr.address !== '::' ? wsAddr.address : 'localhost'
    const wsPort = wsAddr.port
    console.log(`${new Date().toISOString()} WebSocket tracker: ws://${wsHost}:${wsPort}`)
  }
  if (httpAddr && argv['stats'] && !argv['quiet']) {
    const statsAddr = httpAddr
    const statsHost = statsAddr.address !== '::' ? statsAddr.address : 'localhost'
    const statsPort = statsAddr.port
    console.log(`${new Date().toISOString()} Tracker stats: http://${statsHost}:${statsPort}/stats`)
  }
})
