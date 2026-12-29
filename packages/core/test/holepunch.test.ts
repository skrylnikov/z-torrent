import bencode from 'bencode'
import { afterEach, expect, test, vi } from 'vitest'

import { Holepunch } from '../src/lib/holepunch.js'
import type { ZTorrentClient } from '../src/lib/torrent-types.js'
import Wire from '../src/protocol/index.js'
import { UtPex } from '../src/ut-pex/index.js'
import { string2compact } from '../src/utils/string-compact.js'

afterEach(() => vi.useRealTimers())

function node(address: string) {
  vi.useFakeTimers()
  const connect = vi.fn<(addr: string, v2: boolean) => void>()
  const swarm = {
    wires: [] as Wire[],
    metadata: new Uint8Array() as Uint8Array | null,
    paused: false,
    destroyed: false,
    private: false,
    client: {
      utp: true,
      utPex: true,
      torrentPort: 6881,
      address: () => ({ address, port: 6881 }),
    } as ZTorrentClient,
  }
  const punch = new Holepunch(swarm, connect)
  function peer(host: string, incoming = false, id = 2) {
    const wire = new Wire(incoming ? 'tcpIncoming' : 'utpOutgoing')
    wire.remoteAddress = host
    wire.remotePort = incoming ? 52000 : 6881
    swarm.wires.push(wire)
    wire.use(UtPex)
    punch.attach(wire)
    const send = vi.spyOn(wire, 'extended').mockImplementation(() => {})
    wire._onExtended(0, bencode.encode({ m: { ut_holepunch: id, ut_pex: 1 }, p: 6881 }))
    return { wire, send }
  }
  return { swarm, connect, peer, punch }
}

function message(type: number, addr: string, code = 0): Uint8Array {
  return Uint8Array.of(type, addr.startsWith('[') ? 1 : 0, ...string2compact(addr), 0, 0, 0, code)
}

test('PEX → rendezvous → two simultaneous CONNECTs use the advertised listening port', () => {
  const a = node('1.2.3.4')
  const b = node('5.6.7.8')
  const relay = node('9.8.7.6')
  const rb = relay.peer('5.6.7.8')
  const ra = relay.peer('1.2.3.4', true)
  const ar = a.peer('9.8.7.6')
  const br = b.peer('9.8.7.6')
  const target = '5.6.7.8:6881'
  a.punch.rendezvous(target, false)
  expect(ar.send).not.toHaveBeenCalled()
  expect(ra.send).toHaveBeenCalledWith(
    'ut_pex',
    expect.objectContaining({ 'added.f': Uint8Array.of(12) })
  )
  ar.wire._onExtended(1, bencode.encode(ra.send.mock.calls[0]![1]))
  a.punch.rendezvous(target, true)
  a.punch.rendezvous(target, false)
  a.punch.rendezvous(target, false)
  expect(ar.send).toHaveBeenCalledExactlyOnceWith('ut_holepunch', message(0, target))
  ra.wire._onExtended(2, ar.send.mock.calls[0]![1] as Uint8Array)
  expect(rb.send).toHaveBeenCalledExactlyOnceWith('ut_holepunch', message(1, '1.2.3.4:6881'))
  ar.wire._onExtended(2, ra.send.mock.calls[1]![1] as Uint8Array)
  br.wire._onExtended(2, rb.send.mock.calls[0]![1] as Uint8Array)
  expect(a.connect).toHaveBeenCalledExactlyOnceWith(target, false)
  expect(b.connect).toHaveBeenCalledExactlyOnceWith('1.2.3.4:6881', false)
  vi.advanceTimersByTime(61000)
  ar.wire._onExtended(1, bencode.encode({ dropped: string2compact(target) }))
  a.punch.rendezvous(target, false)
  expect(ar.send).toHaveBeenCalledOnce()
})

test('relay errors identify invalid, absent, unsupported and local targets', () => {
  const relay = node('9.8.7.6')
  const { wire, send } = relay.peer('1.2.3.4')
  relay.peer('5.6.7.8', false, 0)
  for (const [addr, code] of [
    ['127.0.0.1:8000', 1],
    ['[::1]:8000', 1],
    ['5.6.7.9:6881', 2],
    ['5.6.7.8:6881', 3],
    ['9.8.7.6:6881', 4],
  ] as const) {
    wire._onExtended(2, message(0, addr))
    expect(send).toHaveBeenLastCalledWith('ut_holepunch', message(2, addr, code))
    vi.advanceTimersByTime(5000)
  }
  expect(send).toHaveBeenCalledTimes(5)
})

test('CONNECT rejects unsafe endpoints, malformed packets, private swarms and disabled extensions', () => {
  const a = node('1.2.3.4')
  const { wire, send } = a.peer('9.8.7.6')
  const valid = message(1, '5.6.7.8:6881')
  for (const data of [
    valid.slice(1),
    message(2, '5.6.7.8:6881', 1),
    message(1, '5.6.7.8:6881', 1),
    message(1, '10.0.0.1:8000'),
    message(1, '5.6.7.8:80'),
    message(1, '[::ffff:5.6.7.8]:8000'),
  ]) {
    wire._onExtended(2, data)
    vi.advanceTimersByTime(5000)
  }
  a.swarm.private = true
  wire._onExtended(2, valid)
  a.swarm.private = false
  wire._onExtended(0, bencode.encode({ m: { ut_holepunch: 0 } }))
  wire._onExtended(2, valid)
  expect(a.connect).not.toHaveBeenCalled()
  expect(send).not.toHaveBeenCalled()
})

test('CONNECT is limited per sender and across the swarm', () => {
  const a = node('1.2.3.4')
  for (let n = 1; n <= 9; n++) {
    const { wire } = a.peer('9.8.7.' + n)
    wire._onExtended(2, message(1, '5.6.7.' + n + ':6881'))
    wire._onExtended(2, message(1, '5.6.7.' + n + ':6882'))
  }
  expect(a.connect).toHaveBeenCalledTimes(8)
  expect(a.connect.mock.calls.every(([addr]) => addr.endsWith(':6881'))).toBe(true)
})

test('PEX waits for metadata and stops when the peer disables the extension', () => {
  const relay = node('9.8.7.6')
  relay.swarm.metadata = null
  const { wire, send } = relay.peer('1.2.3.4')
  relay.peer('5.6.7.8')
  vi.advanceTimersByTime(65000)
  expect(send).not.toHaveBeenCalled()
  relay.swarm.metadata = new Uint8Array()
  relay.swarm.private = true
  vi.advanceTimersByTime(65000)
  expect(send).not.toHaveBeenCalled()
  relay.swarm.private = false
  vi.advanceTimersByTime(65000)
  expect(send).toHaveBeenCalledOnce()
  wire._onExtended(0, bencode.encode({ m: { ut_pex: 0 } }))
  relay.peer('5.6.7.9')
  vi.advanceTimersByTime(65000)
  expect(send).toHaveBeenCalledOnce()
})
