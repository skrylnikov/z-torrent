import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { promisify } from 'node:util'

import { ZTorrent } from '../../packages/node/dist/index.js'

const input = createInterface({ input: process.stdin })
const commands = input[Symbol.asyncIterator]()
const { meta, path, limit, port, host, playbackBps } = JSON.parse((await commands.next()).value)
const client = new ZTorrent({
  maxConns: limit ?? undefined,
  torrentPort: port,
  tcpHost: host,
  tracker: !port,
  dht: false,
  lsd: false,
  utPex: false,
  utp: false,
  natUpnp: false,
  natPmp: false,
  webSeeds: false,
})
let received = 0
let verified = 0
const torrent = client.add(Buffer.from(meta, 'base64'), {
  path,
  playbackBps,
  deselect: !!playbackBps,
})
torrent.on('wire', (wire) =>
  wire.on('download', (bytes) => {
    received += bytes
  })
)
torrent.on('verified', (index) => {
  verified += index === torrent.pieces.length - 1 ? torrent.lastPieceLength : torrent.pieceLength
})
try {
  if (port) {
    await Promise.all([
      torrent.ready || once(torrent, 'ready'),
      client.listening || once(client, 'listening'),
    ])
    if (!playbackBps) torrent.selectStreamPieces(0, torrent.pieces.length - 1)
    console.log(JSON.stringify(client.torrentPort))
  }
  let iterator
  for (;;) {
    const command = await commands.next()
    if (command.done) {
      await iterator?.return()
      break
    }
    if (playbackBps) {
      const [index, seek] = JSON.parse(command.value)
      if (seek) {
        await iterator?.return()
        iterator = torrent.files[0][Symbol.asyncIterator]({ start: index * torrent.pieceLength })
      }
      const { value } = await iterator.next()
      console.log(Buffer.from(value).toString('base64'))
      continue
    }
    if (port) {
      console.log(
        JSON.stringify([
          torrent.bitfield.get(0),
          torrent.done,
          verified,
          received,
          torrent.numPeers,
        ])
      )
      continue
    }
    console.log(
      JSON.stringify([
        torrent.numPeers,
        verified,
        torrent.done,
        received,
        torrent.peerLimit ?? client.maxConns,
        torrent.downloadSpeed,
      ])
    )
  }
} finally {
  await promisify(client.destroy.bind(client))()
}
