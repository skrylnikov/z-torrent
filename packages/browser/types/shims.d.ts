declare module '@thaunknown/simple-peer/lite.js' {
  const Peer: import('@z-torrent/core/tracker').PeerConstructor
  export default Peer
}

declare module 'streamx' {
  export class Transform {
    constructor(opts?: Record<string, unknown>)
  }
  export class Duplex {
    constructor(opts?: Record<string, unknown>)
  }
  export function pipeline(...streams: unknown[]): unknown
}

declare module 'rc4' {
  export default class RC4 {
    constructor(key: Uint8Array | number[])
    randomByte(): number
  }
}
