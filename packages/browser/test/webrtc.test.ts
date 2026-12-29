/* global window, RTCPeerConnection, RTCConfiguration, RTCDataChannel */

import { createHash, randomBytes } from 'node:crypto'
import { createSocket, type Socket } from 'node:dgram'
import { once } from 'node:events'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

import { chromium, firefox, webkit, type Browser, type Page } from '@playwright/test'
import { build } from 'vite'
import { afterAll, beforeAll, describe, expect, test } from 'vitest'

import type { ChunkStoreConstructor } from '@z-torrent/core'
import { createTorrent } from '@z-torrent/node/create'
import { Server } from '@z-torrent/node/tracker'

// Answer IPv4 STUN Binding requests on loopback so peers can connect without LAN access.
function createLocalStunServer(): Socket {
  const socket = createSocket('udp4')
  socket.on('message', (request, peer) => {
    const cookie = 0x2112a442
    if (
      peer.address !== '127.0.0.1' ||
      request.length < 20 ||
      request.readUInt16BE(0) !== 0x0001 ||
      request.readUInt32BE(4) !== cookie
    )
      return

    const response = Buffer.alloc(32)
    response.writeUInt16BE(0x0101, 0) // Binding success
    response.writeUInt16BE(12, 2)
    request.copy(response, 4, 4, 20) // Magic cookie and transaction ID
    response.writeUInt16BE(0x0020, 20) // XOR-MAPPED-ADDRESS
    response.writeUInt16BE(8, 22)
    response.writeUInt16BE(1, 24) // IPv4
    response.writeUInt16BE(peer.port ^ (cookie >>> 16), 26)
    response.writeUInt32BE(0x7f000001 ^ cookie, 28)
    socket.send(response, peer.port, peer.address)
  })
  socket.bind(0, '127.0.0.1')
  return socket
}

const bundles = {
  ZTorrent: new URL('../dist/z-torrent.min.js', import.meta.url),
  WebTorrent: new URL(import.meta.resolve('webtorrent/dist/webtorrent.min.js')),
}

const engines = { chromium, firefox, webkit }
type Engine = keyof typeof engines
const names = Object.keys(engines) as Engine[]
type Client = keyof typeof bundles | 'Vite'

const standalone = [
  ['ZTorrent', 'ZTorrent', 'v1'],
  ['ZTorrent', 'ZTorrent', 'v2'],
  ['ZTorrent', 'ZTorrent', 'hybrid'],
] as const

const sameEngine = [
  ...standalone,
  ['WebTorrent', 'ZTorrent', 'v1'],
  ['ZTorrent', 'WebTorrent', 'v1'],
  ['Vite', 'Vite', 'v1'],
  ['Vite', 'Vite', 'v2'],
  ['Vite', 'Vite', 'hybrid'],
] as const

const cases = names.flatMap((from) =>
  names.flatMap((to) => {
    const firefoxWebKit = from !== to && from !== 'chromium' && to !== 'chromium'
    if (firefoxWebKit !== (process.env['ZT_FIREFOX_WEBKIT'] === '1')) return []
    const transfers = from === to ? sameEngine : standalone
    return transfers.map(([sender, receiver, protocolVersion]) => ({
      from,
      to,
      sender,
      receiver,
      protocolVersion,
    }))
  })
)
type BrowserState = {
  Client: typeof import('../dist/index.js').ZTorrent
  Store?: ChunkStoreConstructor
  received: number
  connections: RTCPeerConnection[]
}

async function openPeer(browser: Browser, kind: Client, origin: string): Promise<Page> {
  const page = await browser.newPage()
  page.on('pageerror', (err) => console.error(kind, err.message))
  page.on('console', (msg) => {
    if (msg.type() === 'warning' || msg.type() === 'error') console.warn(kind, msg.text())
  })
  await page.goto(origin)
  await page.evaluate(() => {
    const state = window as unknown as BrowserState
    state.received = 0
    state.connections = []
    // Observe native data-channel messages on both locally and remotely opened channels.
    function observe(channel: RTCDataChannel): void {
      channel.addEventListener('message', ({ data }) => {
        if (data instanceof ArrayBuffer) state.received += data.byteLength
        if (data instanceof Blob) state.received += data.size
      })
    }
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(config?: RTCConfiguration) {
        super(config)
        state.connections.push(this)
        this.addEventListener('datachannel', ({ channel }) => observe(channel))
      }
      override createDataChannel(
        ...args: Parameters<RTCPeerConnection['createDataChannel']>
      ): RTCDataChannel {
        const channel = super.createDataChannel(...args)
        observe(channel)
        return channel
      }
    }
  })
  const supported = await page.evaluate(`import('/${kind}.js').then(m => {
    window.Client = m.ZTorrent ?? m.default
    return window.Client.WEBRTC_SUPPORT
  })`)
  expect(supported).toBe(true)
  if (kind === 'WebTorrent') {
    await page.evaluate("import('/store.js').then(m => { window.Store = m.MemoryChunkStore })")
  }
  return page
}

interface Transfer {
  magnet?: string
  received?: number
  digest?: string
  size?: number
  version?: string
  wires?: (string | null)[]
}

async function transfer(
  page: Page,
  id: string,
  rtcConfig: RTCConfiguration,
  content?: string
): Promise<Transfer> {
  return page.evaluate(
    async ({ id, rtcConfig, content }) => {
      const state = window as unknown as BrowserState
      const client = new state.Client({
        tracker: {
          rtcConfig,
          getAnnounceOpts: () => ({ numwant: 1 }),
        },
        dht: false,
        lsd: false,
        utPex: false,
        webSeeds: false,
      })
      const decode = (base64: string): Uint8Array =>
        Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))
      const torrent = client.add(
        content ? decode(id) : id,
        state.Store ? { store: state.Store } : {}
      )
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(() => {
          const phase = content ? 'Seed failed to load' : 'WebRTC download stalled'
          const ice = state.connections.map((pc) => pc.iceConnectionState)
          reject(
            new Error(
              `${phase} (ICE ${ice.join(', ') || 'no peers'}, ${state.received} bytes, ${torrent.wires.length} wires)`
            )
          )
        }, 15000)
        client.on('error', reject)
        torrent.on('error', reject)
        torrent.on('warning', (err: Error) => console.warn(err.message))
        torrent.once('done', () => {
          clearTimeout(timer)
          resolve()
        })
        if (content)
          torrent.once('ready', () => {
            void torrent.load([[decode(content)]], (err) => {
              if (err) reject(err)
            })
          })
      })
      if (content) return { magnet: torrent.magnetURI }
      const bytes = await torrent.files[0]!.arrayBuffer()
      const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
      return {
        received: state.received,
        ...(torrent.version ? { version: torrent.version } : {}),
        size: bytes.byteLength,
        digest: Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join(''),
        wires: torrent.wires.map((wire) => wire.type),
      }
    },
    { id, rtcConfig, content }
  )
}

describe.runIf(process.env['Z_TORRENT_WEBRTC'] === '1')('WebRTC', () => {
  const browsers = new Map<Engine, Browser>()
  async function getBrowser(engine: Engine): Promise<Browser> {
    let browser = browsers.get(engine)
    if (!browser) {
      const channel = engine === 'chromium' ? process.env['ZT_CHROMIUM_CHANNEL'] : undefined
      // Linux runners lack multicast DNS for resolving peers' .local host candidates.
      const linuxCI = process.platform === 'linux' && process.env['GITHUB_ACTIONS'] === 'true'
      browser = await engines[engine].launch({
        ...(channel ? { channel } : {}),
        args:
          linuxCI && engine === 'chromium' ? ['--disable-features=WebRtcHideLocalIpsWithMdns'] : [],
        ...(linuxCI && engine === 'firefox'
          ? { firefoxUserPrefs: { 'media.peerconnection.ice.obfuscate_host_addresses': false } }
          : {}),
      })
      browsers.set(engine, browser)
      console.log(channel ?? engine, browser.version())
    }
    return browser
  }
  let stunServer: Socket
  let viteClient: string
  let memoryStore: string
  beforeAll(async () => {
    stunServer = createLocalStunServer()
    await once(stunServer, 'listening')
    viteClient = await bundle(new URL('../dist/index.js', import.meta.url))
    memoryStore = await bundle(new URL(import.meta.resolve('@z-torrent/core/utils')))
  })

  async function bundle(entry: URL): Promise<string> {
    const output = await build({
      configFile: false,
      logLevel: 'error',
      build: {
        write: false,
        rollupOptions: {
          input: fileURLToPath(entry),
          preserveEntrySignatures: 'strict',
          output: { inlineDynamicImports: true },
        },
      },
    })
    if (!('output' in output)) throw new Error('Expected a single Vite build')
    return output.output[0].code
  }
  afterAll(async () => {
    stunServer.close()
    await Promise.all([...browsers.values()].map((browser) => browser.close()))
  })

  test.each(cases)(
    '$from → $to · $sender → $receiver via $protocolVersion magnet',
    async ({ from, to, sender, receiver, protocolVersion }) => {
      const sourceBrowser = await getBrowser(from)
      const targetBrowser = await getBrowser(to)
      const tracker = new Server({ http: false, udp: false, ws: true, stats: false })
      tracker.on('warning', (err: Error) => console.warn(err.message))
      tracker.http!.prependListener('request', (req, res) => {
        if (req.url === '/') {
          res
            .writeHead(200, { 'Content-Type': 'text/html' })
            .end('<!doctype html><link rel="icon" href="data:,">')
        } else if (req.url === '/Vite.js' || req.url === '/store.js') {
          res
            .writeHead(200, { 'Content-Type': 'text/javascript' })
            .end(req.url === '/Vite.js' ? viteClient : memoryStore)
        } else if (req.url === '/WebTorrent.js' || req.url === '/ZTorrent.js') {
          const bundle = req.url === '/WebTorrent.js' ? bundles.WebTorrent : bundles.ZTorrent
          res.writeHead(200, { 'Content-Type': 'text/javascript' }).end(readFileSync(bundle))
        } else res.writeHead(404).end()
      })
      const listening = new Promise<void>((resolve, reject) => {
        tracker.once('listening', resolve)
        tracker.once('error', reject)
      })
      tracker.listen(0, '127.0.0.1')
      await listening
      try {
        const address = tracker.http!.address()
        if (!address || typeof address === 'string') throw new Error('Missing local tracker port')
        const origin = 'http://127.0.0.1:' + address.port
        const ws = 'ws://127.0.0.1:' + address.port
        const input = randomBytes(256 * 1024 + 17)
        const metainfo = await new Promise<Uint8Array>((resolve, reject) => {
          createTorrent(
            input,
            { name: 'file.bin', pieceLength: 32768, announce: [ws], protocolVersion },
            (err, buf) => (err ? reject(err) : resolve(buf!))
          )
        })
        const source = await openPeer(sourceBrowser, sender, origin)
        const target = await openPeer(targetBrowser, receiver, origin)
        const announced = new Promise<void>((resolve, reject) => {
          const timer = setTimeout(
            () => reject(new Error('Seed did not announce to tracker')),
            6000
          )
          tracker.once('start', () => {
            clearTimeout(timer)
            resolve()
          })
        })
        const stun = 'stun:127.0.0.1:' + stunServer.address().port
        const rtcConfig = { iceServers: [{ urls: stun }] }
        const [seed] = await Promise.all([
          transfer(
            source,
            Buffer.from(metainfo).toString('base64'),
            rtcConfig,
            input.toString('base64')
          ),
          announced,
        ])
        expect(seed.magnet).toMatch(/^magnet:\?/)
        expect(seed.magnet).toContain(encodeURIComponent(ws))
        const result = await transfer(target, seed.magnet!, rtcConfig)
        if (receiver !== 'WebTorrent') expect(result.version).toBe(protocolVersion)
        expect(result.digest).toBe(createHash('sha256').update(input).digest('hex'))
        expect(result.size).toBe(input.length)
        expect(result.received).toBeGreaterThanOrEqual(input.length)
        expect(result.wires).toContain('webrtc')
      } finally {
        const contexts = new Set([...sourceBrowser.contexts(), ...targetBrowser.contexts()])
        await Promise.all([...contexts].map((ctx) => ctx.close()))
        await new Promise<void>((resolve) => tracker.close(resolve))
      }
    }
  )
})
