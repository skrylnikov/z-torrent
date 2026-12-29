import { createServer } from 'node:http'

import { expect, onTestFinished, test, vi } from 'vitest'

import { WebConn } from '@z-torrent/core'
import { parseTorrentSync, toTorrentFile } from '@z-torrent/core/parse'
import { MemoryChunkStore } from '@z-torrent/core/utils'

import { ZTorrent } from '../../dist/index.js'
import { LOCAL_CLIENT_OPTIONS, listeningPort, waitForEvent } from '../common.js'
import { createTorrentPromise } from '../create/helpers.js'

function localClient(webSeeds = true): ZTorrent {
  const client = new ZTorrent({ ...LOCAL_CLIENT_OPTIONS, utp: false, webSeeds })
  onTestFinished(() => new Promise<void>((resolve) => client.destroy(resolve)))
  return client
}

test('BEP 17 retries after 503 and downloads pieces across files', async () => {
  const files = [Buffer.alloc(10000, 1), Buffer.alloc(10000, 2)]
  const content = Buffer.concat(files)
  const requests: string[] = []
  const times: number[] = []
  const server = createServer((req, res) => {
    requests.push(req.url!)
    times.push(Date.now())
    if (requests.length === 1) {
      res.writeHead(503)
      res.end('1\n')
      return
    }
    const index = Number(new URL(req.url!, 'http://localhost').searchParams.get('piece'))
    res.end(content.subarray(index * 16384, (index + 1) * 16384))
  })
  server.listen(0, '127.0.0.1')
  await waitForEvent(server, 'listening')
  onTestFinished(() => {
    server.close()
  })
  const seed = `http://127.0.0.1:${listeningPort(server)}/seed?key=a%20b`
  const raw = await createTorrentPromise(files, {
    name: 'files',
    pieceLength: 16384,
    announce: [],
    httpSeeds: [seed, seed],
  })
  const meta = parseTorrentSync(raw)
  expect(meta.httpSeeds).toEqual([seed])
  expect(parseTorrentSync(toTorrentFile({ ...meta, httpSeeds: [] })).infoHash).toBe(meta.infoHash)
  const torrent = localClient().add(raw, { store: MemoryChunkStore })
  await waitForEvent(torrent, 'done')
  expect(parseTorrentSync(torrent.torrentFile!).httpSeeds).toEqual([seed])
  expect(torrent.magnetURI).not.toContain('seed')
  expect(times[1]! - times[0]!).toBeGreaterThanOrEqual(950)
  const query = '/seed?key=a%20b&info_hash=' + meta.infoHash!.replace(/../g, '%$&') + '&piece='
  expect(requests.slice(1).sort()).toEqual([query + '0', query + '1'])
  for (const [i, file] of torrent.files.entries()) {
    expect(Buffer.from(await file.arrayBuffer()).equals(files[i]!)).toBe(true)
  }
})

test('BEP 17 respects webSeeds and skips conflicting parameters', async () => {
  const seed = 'http://127.0.0.1/seed'
  const raw = await createTorrentPromise(Buffer.from('data'), { announce: [] })
  for (const webSeeds of [false, true]) {
    const torrent = localClient(webSeeds).add(raw, {
      store: MemoryChunkStore,
      httpSeeds: [webSeeds ? seed + '?%70iece=1' : seed],
    })
    const peer = vi.fn()
    torrent.on('peer', peer)
    await waitForEvent(torrent, 'ready')
    expect(peer).not.toHaveBeenCalled()
  }
})

test('BEP 17 requests piece-relative ranges and rejects oversized responses', async () => {
  const fetcher = vi.fn<typeof fetch>(async () => new Response('abc'))
  vi.stubGlobal('fetch', fetcher)
  const web = new WebConn(
    'http://seed.invalid/',
    { pieces: [null, null], pieceLength: 8, lastPieceLength: 6 } as never,
    'ff'.repeat(20)
  )
  onTestFinished(() => {
    web.destroy()
    vi.unstubAllGlobals()
  })
  await web.httpRequest(1, 2, 3, (err, data) => {
    expect(err).toBeNull()
    expect(new TextDecoder().decode(data)).toBe('abc')
  })
  expect((fetcher.mock.calls[0]![0] as URL).href).toBe(
    'http://seed.invalid/?info_hash=' + '%ff'.repeat(20) + '&piece=1&ranges=2-4'
  )
  await web.httpRequest(1, 2, 2, (err) => expect(err?.message).toContain('Oversized'))
})
