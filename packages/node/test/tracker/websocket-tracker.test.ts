import Peer from '@thaunknown/simple-peer/lite.js'
import { test, expect, describe, vi } from 'vitest'
import { EventEmitter } from 'eventemitter3'
import { hex2bin, text2arr } from 'uint8-util'
import { createTrackerClient, WebSocketTracker } from '@z-torrent/core/tracker'

// ---------------------------------------------------------------------------
// Minimal mock helpers
// ---------------------------------------------------------------------------

const INFO_HASH_HEX = '4cb67059ed6bd08362da625b3ae77f6f4a075705'
const PEER_ID_HEX = '3031323334353637383930313233343536373839'
const PEER_ID2_HEX = '3132333435363738393031323334353637383930'

/** Creates a minimal TrackerClientContext stub. */
function createMockClient() {
  const emitter = new EventEmitter()
  const client = Object.assign(emitter, {
    infoHash: INFO_HASH_HEX,
    peerId: PEER_ID_HEX,
    infoHashBinary: hex2bin(INFO_HASH_HEX),
    peerIdBinary: hex2bin(PEER_ID_HEX),
    infoHashBuffer: new Uint8Array(20),
    peerIdBuffer: new Uint8Array(20),
    port: 6881,
    userAgent: undefined,
    rtcConfig: undefined,
    wrtc: undefined,
    proxyOpts: undefined,
    getDefaultAnnounceOpts: () => ({ numwant: 0, event: 'started' }),
  })
  return client
}

function createMockSocket(connected = false) {
  const events = new EventEmitter()
  return {
    OPEN: 1,
    CLOSED: 3,
    readyState: connected ? 1 : 0,
    binaryType: 'blob',
    addEventListener: events.on.bind(events),
    emit: events.emit.bind(events),
    send: vi.fn((_message: string): void => {}),
    close: vi.fn(),
  }
}

function createTrackerWithMockSocket(connected = false) {
  const client = createMockClient()
  const url = `ws://fake-tracker-${Math.random().toString(36).slice(2)}.test`
  const socket = createMockSocket(connected)
  const tracker = new WebSocketTracker(client, url, Peer, () => socket)
  return { tracker, client, socket }
}

test('a proxy requires a socket factory and never reuses a direct socket', async () => {
  const announce = 'wss://tracker.invalid'
  const proxyOpts = { httpsAgent: {} }
  const Client = createTrackerClient(null, null, Peer)
  const direct = new WebSocketTracker(createMockClient(), announce, Peer, () => createMockSocket())
  const client = new Client({
    announce,
    proxyOpts,
    peerId: PEER_ID_HEX,
    infoHash: INFO_HASH_HEX,
    port: 6881,
    wrtc: {},
  })
  const warning = vi.fn<(error: Error) => void>()
  client.on('warning', warning)
  const factory = vi.fn(() => createMockSocket())
  const proxied = new WebSocketTracker(
    Object.assign(createMockClient(), { proxyOpts }),
    announce,
    Peer,
    factory
  )
  try {
    await Promise.resolve()
    expect(warning.mock.calls[0]?.[0].message).toContain('proxy')
    expect(factory).toHaveBeenCalledWith(announce, proxyOpts.httpsAgent)
    expect(proxied.socket).not.toBe(direct.socket)
  } finally {
    client.destroy()
    direct.destroy()
    proxied.destroy()
  }
})

test('pooled socket drains pending requests and receives binary responses', () => {
  const { tracker, client, socket } = createTrackerWithMockSocket()
  const other = new WebSocketTracker(client, tracker.announceUrl, Peer)
  const update = vi.fn()
  client.on('update', update)
  try {
    expect(other.socket).toBe(socket)
    tracker.announce({ numwant: 0 })
    other.scrape({})
    expect(socket.send).not.toHaveBeenCalled()
    socket.readyState = socket.OPEN
    socket.emit('open')
    expect(socket.send).toHaveBeenCalledTimes(2)
    expect(socket.binaryType).toBe('arraybuffer')
    tracker.destroy()
    expect(socket.close).not.toHaveBeenCalled()
    const reply = JSON.stringify({
      action: 'announce',
      info_hash: client.infoHashBinary,
      complete: 1,
    })
    socket.emit('message', { data: new TextEncoder().encode(reply).buffer })
    expect(update).toHaveBeenCalledOnce()
  } finally {
    tracker.destroy()
    other.destroy()
  }
  expect(socket.close).toHaveBeenCalledOnce()
})

test('reconnects once after an error and cancels retries on destroy', () => {
  vi.useFakeTimers()
  const client = createMockClient()
  const first = createMockSocket()
  const next = createMockSocket()
  const open = vi.fn(() => next).mockReturnValueOnce(first)
  const tracker = new WebSocketTracker(client, 'ws://retry.test', Peer, open)
  try {
    first.emit('error')
    first.emit('close')
    vi.runOnlyPendingTimers()
    expect(open).toHaveBeenCalledTimes(2)
    next.readyState = next.OPEN
    next.emit('open')
    expect(next.send).toHaveBeenCalledOnce()
    next.readyState = next.CLOSED
    next.emit('close')
    tracker.destroy()
    vi.runOnlyPendingTimers()
    expect(open).toHaveBeenCalledTimes(2)
  } finally {
    tracker.destroy()
    vi.useRealTimers()
  }
})

test('sends offers and answers when SDP arrives after the ICE buffer expires', async () => {
  const { tracker } = createTrackerWithMockSocket(true)
  const offerPeer = Object.assign(new EventEmitter(), { destroy() {}, signal() {} })
  const answerPeer = Object.assign(new EventEmitter(), { destroy() {}, signal() {} })
  tracker._createPeer = (opts?: { initiator?: boolean }) =>
    opts?.initiator ? offerPeer : answerPeer
  const messages: string[] = []
  tracker.socket!.send = (message: string): void => {
    const response = JSON.parse(message) as { answer: { type: string } }
    messages.push(response.answer.type)
  }
  try {
    let count = 0
    tracker._generateOffers(1, (offers: unknown[]) => {
      count += offers.length
    })
    tracker._onAnnounceResponse({
      action: 'announce',
      info_hash: tracker.client.infoHashBinary,
      peer_id: hex2bin(PEER_ID2_HEX),
      offer_id: hex2bin(INFO_HASH_HEX),
      offer: { type: 'offer', sdp: 'v=0' },
    })
    await new Promise<void>((resolve) => setTimeout(resolve, 250))
    offerPeer.emit('signal', { type: 'offer', sdp: 'v=0' })
    answerPeer.emit('signal', { type: 'answer', sdp: 'v=0' })
    expect(count).toBe(1)
    expect(messages).toEqual(['answer'])
  } finally {
    tracker.destroy()
  }
})

// ---------------------------------------------------------------------------
// SDP mutation tests
// ---------------------------------------------------------------------------

describe('WebSocketTracker SDP mutation — answer response path', () => {
  function simulateAnswerResponse(
    tracker: WebSocketTracker,
    answer: { type: 'answer' | 'offer'; sdp: string }
  ) {
    const offerId =
      '\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f\x10\x11\x12\x13\x14'
    const offerIdHex = '0102030405060708090a0b0c0d0e0f1011121314'

    class FakePeer extends EventEmitter {
      id = null
      trackerTimeout = null
      destroyed = false
      _signaled?: typeof answer
      destroy(): void {}
      signal(data: typeof answer): void {
        this._signaled = data
      }
    }
    const fakePeer = new FakePeer()
    tracker.peers[offerIdHex] = fakePeer as unknown as (typeof tracker.peers)[string]
    const data = {
      action: 'announce' as const,
      info_hash: tracker.client.infoHashBinary,
      peer_id: hex2bin(PEER_ID2_HEX),
      offer_id: offerId,
      answer,
    }

    tracker._onAnnounceResponse(data)

    if (!fakePeer._signaled) throw new Error('Missing answer signal')
    return { _signaled: fakePeer._signaled }
  }

  test('mutates SDP when answer has type "offer" — fixes actpass→active and type→answer', () => {
    const { tracker } = createTrackerWithMockSocket(true)

    const badAnswer = {
      type: 'offer' as const,
      sdp: 'v=0\r\na=setup:actpass\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n',
    }

    const fakePeer = simulateAnswerResponse(tracker, badAnswer)

    expect(fakePeer._signaled).toBeDefined()
    expect(fakePeer._signaled.type).toBe('answer')
    expect(fakePeer._signaled.sdp).not.toContain('a=setup:actpass')
    expect(fakePeer._signaled.sdp).toContain('a=setup:active')

    tracker.destroy()
  })

  test('does not mutate SDP when answer has correct type "answer"', () => {
    const { tracker } = createTrackerWithMockSocket(true)

    const goodAnswer = {
      type: 'answer' as const,
      sdp: 'v=0\r\na=setup:active\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n',
    }

    const fakePeer = simulateAnswerResponse(tracker, goodAnswer)

    expect(fakePeer._signaled).toBeDefined()
    expect(fakePeer._signaled.type).toBe('answer')
    expect(fakePeer._signaled.sdp).toContain('a=setup:active')

    tracker.destroy()
  })

  test('mutates only the a=setup:actpass lines, not unrelated SDP lines', () => {
    const { tracker } = createTrackerWithMockSocket(true)

    const multiLineSdp =
      'v=0\r\n' +
      'o=- 123 2 IN IP4 127.0.0.1\r\n' +
      'a=setup:actpass\r\n' +
      'a=group:BUNDLE 0\r\n' +
      'a=setup:actpass\r\n' +
      'm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n'

    const fakePeer = simulateAnswerResponse(tracker, {
      type: 'offer' as const,
      sdp: multiLineSdp,
    })

    const mutatedSdp: string = fakePeer._signaled.sdp
    expect((mutatedSdp.match(/a=setup:active/g) ?? []).length).toBe(2)
    expect(mutatedSdp).not.toContain('a=setup:actpass')
    expect(mutatedSdp).toContain('a=group:BUNDLE 0')

    tracker.destroy()
  })
})

// ---------------------------------------------------------------------------
// _onSocketData parsing tests
// ---------------------------------------------------------------------------

describe('WebSocketTracker _onSocketData', () => {
  test('emits warning on invalid JSON', () => {
    const { tracker, client } = createTrackerWithMockSocket(true)

    const warnings: Error[] = []
    client.on('warning', (err: Error) => warnings.push(err))

    tracker._onSocketData(text2arr('not-valid-json'))

    expect(warnings.length).toBe(1)
    expect(warnings[0]!.message).toContain('Invalid tracker response')

    tracker.destroy()
  })

  test('emits warning for unknown action in response', () => {
    const { tracker, client } = createTrackerWithMockSocket(true)

    const warnings: Error[] = []
    client.on('warning', (err: Error) => warnings.push(err))

    tracker._startReconnectTimer = () => {}

    tracker._onSocketData(text2arr(JSON.stringify({ action: 'unknown-action' })))

    expect(warnings.length).toBeGreaterThanOrEqual(1)
  })
})

test('invalid WebSocket messages are reported without disrupting subsequent updates', (): void => {
  const { tracker, client } = createTrackerWithMockSocket(true)
  const warnings: Error[] = []
  const updates: unknown[] = []
  client.on('warning', (err: Error) => warnings.push(err))
  client.on('update', (update: unknown) => updates.push(update))
  try {
    tracker._onSocketData('null')
    tracker._onSocketData('{"action":"announce"}')
    tracker._onSocketData(
      JSON.stringify({ action: 'announce' as const, info_hash: client.infoHashBinary, complete: 1 })
    )
    expect(warnings).toHaveLength(2)
    expect(updates).toMatchObject([{ infoHash: INFO_HASH_HEX, complete: 1 }])
  } finally {
    tracker.destroy()
  }
})

describe('library session v1', () => {
  const options = {
    library: true,
    infoHash: INFO_HASH_HEX,
    peerId: PEER_ID_HEX,
    port: 6881,
    announce: ['wss://seed.test', 'https://seed.test/announce'],
    wrtc: {},
  }
  function socketV1() {
    const socket = createMockSocket(true)
    return Object.assign(socket, {
      sessionV1: true,
      ping: vi.fn(),
      once: vi.fn(),
      reply(message: object): void {
        socket.emit('message', { data: JSON.stringify(message) })
      },
      ready(): void {
        socket.emit('open')
        this.reply({ action: 'ready', version: 1, batch: 2048, heartbeat: 30 })
        vi.advanceTimersByTime(20)
      },
    })
  }

  test('one heartbeat, targeted public demand, removal and reconnect with only live seeds', () => {
    vi.useFakeTimers()
    const first = socketV1()
    const second = socketV1()
    const open = vi.fn(() => second).mockReturnValueOnce(first)
    const Client = createTrackerClient(null, null, Peer, open)
    const a = new Client(options)
    const b = new Client({ ...options, infoHash: 'ff'.repeat(20), connections: () => 270 })
    const demand = vi.fn()
    const updated = vi.fn()
    b.on('demand', demand)
    b.on('update', updated)
    try {
      a.start({ left: 0 })
      b.start({ left: 0 })
      b.complete({ left: 0 })
      first.ready()
      expect(open).toHaveBeenCalledOnce()
      expect(first.send).toHaveBeenLastCalledWith(
        Uint8Array.of(1, ...a.infoHashBuffer, ...b.infoHashBuffer)
      )
      expect(updated).not.toHaveBeenCalled()
      first.reply({ action: 'ack', op: 1, count: 2 })
      expect(updated).toHaveBeenCalledOnce()
      first.reply({ action: 'demand', info_hash: a.infoHashBinary, peer: '8.8.8.8:123' })
      for (const peer of [
        '127.0.0.1:99',
        '[::ffff:127.0.0.1]:80',
        'example.org:443',
        '8.8.8.8:65536',
        '8.8.8.8:4567',
      ])
        first.reply({ action: 'demand', info_hash: b.infoHashBinary, peer })
      expect(demand.mock.calls).toEqual([['8.8.8.8:4567']])
      a.stop()
      vi.advanceTimersByTime(20)
      expect(first.send).toHaveBeenLastCalledWith(Uint8Array.of(2, ...a.infoHashBuffer))
      first.reply({ action: 'ack', op: 2, count: 1 })
      vi.advanceTimersByTime(30000)
      expect(first.ping).toHaveBeenCalledWith(Uint8Array.of(0, 0, 1, 14))
      first.emit('close')
      vi.advanceTimersByTime(1000)
      second.ready()
      expect(second.send).toHaveBeenLastCalledWith(Uint8Array.of(1, ...b.infoHashBuffer))
      second.reply({ action: 'ack', op: 1, count: 1 })
      b.destroy()
      expect(second.close).toHaveBeenCalledOnce()
      expect(vi.getTimerCount()).toBe(0)
    } finally {
      a.destroy()
      b.destroy()
      vi.useRealTimers()
    }
  })

  test('only rejected hashes switch to ordinary announces', () => {
    vi.useFakeTimers()
    const first = socketV1()
    const legacy = createMockSocket(true)
    const Client = createTrackerClient(
      null,
      null,
      Peer,
      vi.fn(() => legacy).mockReturnValueOnce(first)
    )
    const a = new Client(options)
    const b = new Client({ ...options, infoHash: 'ff'.repeat(20) })
    try {
      a.start({ left: 0 })
      b.start({ left: 0 })
      first.ready()
      first.reply({ action: 'ack', op: 1, count: 2, failed: [1] })
      expect(first.close).not.toHaveBeenCalled()
      expect(legacy.send).toHaveBeenCalledOnce()
      expect(JSON.parse(legacy.send.mock.calls[0]![0])).toMatchObject({
        action: 'announce',
        info_hash: b.infoHashBinary,
      })
      const scraped = vi.fn()
      a.on('scrape', scraped)
      a.scrape()
      first.reply({ action: 'scrape', files: { [a.infoHashBinary]: { complete: 1 } } })
      expect(scraped).toHaveBeenCalledWith(
        expect.objectContaining({ infoHash: a.infoHash, complete: 1 })
      )
    } finally {
      a.destroy()
      b.destroy()
      vi.useRealTimers()
    }
  })

  test('browser sessions keep one heartbeat and leave when a seed loses a piece', () => {
    vi.useFakeTimers()
    const socket = createMockSocket(true)
    const ordinary = createMockSocket(true)
    const open = vi.fn(() => ordinary).mockReturnValueOnce(socket)
    vi.stubGlobal('WebSocket', function () {
      return open()
    })
    const Client = createTrackerClient(null, null, Peer)
    const client = new Client({ ...options, announce: 'wss://seed.test' })
    try {
      client.start({ left: 0 })
      socket.emit('open')
      expect(JSON.parse(socket.send.mock.calls[0]![0])).toMatchObject({
        action: 'hello',
        tcp: false,
        utp: false,
      })
      socket.emit('message', {
        data: JSON.stringify({ action: 'ready', version: 1, batch: 2048, heartbeat: 30 }),
      })
      vi.advanceTimersByTime(20)
      socket.emit('message', { data: JSON.stringify({ action: 'ack', op: 1, count: 1 }) })
      vi.advanceTimersByTime(30000)
      expect(socket.send).toHaveBeenLastCalledWith(
        JSON.stringify({ action: 'scrape', info_hash: client.infoHashBinary })
      )
      ordinary.readyState = 0
      client.update({ left: 10 })
      expect(socket.close).toHaveBeenCalledOnce()
      expect(open).toHaveBeenCalledTimes(2)
    } finally {
      client.destroy()
      vi.unstubAllGlobals()
      vi.useRealTimers()
    }
  })

  test('does not send a hello without the Node upgrade header', () => {
    const first = createMockSocket(true)
    const legacy = createMockSocket(true)
    const Client = createTrackerClient(
      null,
      null,
      Peer,
      vi.fn(() => legacy).mockReturnValueOnce(first)
    )
    const client = new Client(options)
    try {
      client.start({ left: 0 })
      first.emit('open')
      expect(first.send).not.toHaveBeenCalled()
      expect(JSON.parse(legacy.send.mock.calls[0]![0])).toMatchObject({ action: 'announce' })
    } finally {
      client.destroy()
    }
  })
})
