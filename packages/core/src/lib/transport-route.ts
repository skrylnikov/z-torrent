export type Transport = 'tcp' | 'utp'
export const HEAD_START = 250
const SLOW_BPS = 250_000

class Path {
  handshake?: number
  bps?: number
  failures = 0

  cost(measured: boolean): number {
    const payload = measured ? Math.min(8000, (256 * 1024 * 1000) / (this.bps ?? SLOW_BPS)) : 0
    return (this.handshake ?? HEAD_START) + payload + this.failures * 2000
  }
}

export class TransportRoute {
  tcp = new Path()
  utp = new Path()
  last: Transport = 'tcp'
  learned = performance.now()
  lastProbe = -Infinity

  preference(): Transport {
    const { tcp, utp } = this
    if (tcp.handshake == null) return utp.failures <= tcp.failures ? 'utp' : 'tcp'
    if (utp.handshake == null) return tcp.failures > utp.failures ? 'utp' : 'tcp'
    const measured = tcp.bps != null || utp.bps != null
    const diff = tcp.cost(measured) - utp.cost(measured)
    return diff === 0 ? this.last : diff < 0 ? 'tcp' : 'utp'
  }

  success(type: Transport, elapsed: number): void {
    this.learned = performance.now()
    this.last = type
    const path = this[type]
    path.handshake = ((path.handshake ?? elapsed) + elapsed) / 2
    path.failures = Math.max(0, path.failures - 1)
  }

  sample(type: Transport, bps: number, slow: boolean): boolean {
    this.learned = performance.now()
    const path = this[type]
    const degraded = bps === 0 || (bps < SLOW_BPS && path.bps != null && bps < path.bps / 3)
    if (!degraded) {
      path.bps = ((path.bps ?? bps) + bps) / 2
      path.failures = 0
    } else if (slow) path.bps = bps
    return degraded
  }
}
