import type { Torrent } from '@z-torrent/core'
import { fixtures } from '@z-torrent/fixtures'
import { MemoryChunkStore } from '@z-torrent/core/utils'
import { test, expect } from 'vitest'
import { LOCAL_CLIENT_OPTIONS } from '../common.js'
import { ZTorrent } from '../../dist/index.js'

const DOWNLOAD_SPEED_LIMIT = 200 * 1000
const UPLOAD_SPEED_LIMIT = 200 * 1000

function testSpeed(
  downloaderOpts: import('../../dist/index.js').ZTorrentNodeOpts,
  uploaderOpts: import('../../dist/index.js').ZTorrentNodeOpts,
  cb: (downloadSpeeds: number[], uploadSpeeds: number[]) => void
) {
  const { downloadLimit, ...restDownloaderOpts } = downloaderOpts
  const { uploadLimit, ...restUploaderOpts } = uploaderOpts

  return new Promise<void>((resolve, reject) => {
    const client1 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false, ...restDownloaderOpts })
    const client2 = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false, ...restUploaderOpts })

    if (downloadLimit) client1.throttleDownload(downloadLimit)
    if (uploadLimit) client2.throttleUpload(uploadLimit)

    client1.on('error', (err) => {
      throw err
    })
    client1.on('warning', (err) => {
      throw err
    })

    client2.on('error', (err) => {
      throw err
    })
    client2.on('warning', (err) => {
      throw err
    })

    const downloadSpeeds: number[] = []
    const uploadSpeeds: number[] = []

    client2.seed(
      fixtures.leaves.content,
      {
        name: 'Leaves of Grass by Walt Whitman.epub',
        announce: [],
      },
      (torrent: Torrent) => {
        torrent.on('upload', () => {
          uploadSpeeds.push(torrent.uploadSpeed)
        })
      }
    )

    client2.on('listening', () => {
      const torrent = client1.add(fixtures.leaves.parsedTorrent!.infoHash, {
        store: MemoryChunkStore,
      })

      torrent.once('infoHash', () => {
        torrent.addPeer(`127.0.0.1:${client2.torrentPort}`)
      })

      torrent.on('download', () => {
        downloadSpeeds.push(torrent.downloadSpeed)
      })

      torrent.once('done', () => {
        client2.destroy((uploadError?: Error | null) => {
          client1.destroy((downloadError?: Error | null) => {
            if (uploadError || downloadError) return reject(uploadError || downloadError)
            try {
              cb(downloadSpeeds, uploadSpeeds)
              resolve()
            } catch (error) {
              reject(error)
            }
          })
        })
      })
    })
  })
}

test('Limit download speed by methods when tcp connection', async () => {
  await testSpeed({ downloadLimit: DOWNLOAD_SPEED_LIMIT }, {}, (downloadSpeeds) => {
    expect(downloadSpeeds.every((s) => s <= DOWNLOAD_SPEED_LIMIT)).toBeTruthy()
  })
})

test('Limit upload speed by methods when tcp connection', async () => {
  await testSpeed({}, { uploadLimit: UPLOAD_SPEED_LIMIT }, (_, uploadSpeeds) => {
    expect(uploadSpeeds.every((s) => s <= UPLOAD_SPEED_LIMIT)).toBeTruthy()
  })
})

test('Limit download speed by methods when utp connection', async () => {
  await testSpeed(
    { utp: true, downloadLimit: DOWNLOAD_SPEED_LIMIT },
    { utp: true },
    (downloadSpeeds) => {
      expect(downloadSpeeds.every((s) => s <= DOWNLOAD_SPEED_LIMIT)).toBeTruthy()
    }
  )
})

test('Limit upload speed by methods when utp connection', async () => {
  await testSpeed(
    { utp: true },
    { utp: true, uploadLimit: UPLOAD_SPEED_LIMIT },
    (_, uploadSpeeds) => {
      expect(uploadSpeeds.every((s) => s <= UPLOAD_SPEED_LIMIT)).toBeTruthy()
    }
  )
})
