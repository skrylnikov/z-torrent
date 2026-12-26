import fs from 'fs'
import path, { dirname } from 'path'
import { parseTorrentSync, toMagnetURI, type Instance } from '@z-torrent/core/parse'
import { fileURLToPath } from 'url'

const __filename = fileURLToPath(import.meta.url)
const __dirname = dirname(__filename)

type ParsedFixture = Instance &
  Required<
    Pick<
      Instance,
      | 'info'
      | 'infoHash'
      | 'infoHashBuffer'
      | 'name'
      | 'files'
      | 'length'
      | 'pieceLength'
      | 'pieces'
      | 'announce'
    >
  >
function parseFixture(data: Buffer): ParsedFixture {
  const parsed = parseTorrentSync(data)
  const { info, infoHash, infoHashBuffer, name, files, length, pieceLength, pieces, announce } =
    parsed
  if (
    !info ||
    !infoHash ||
    !infoHashBuffer ||
    !name ||
    !files ||
    length == null ||
    !pieceLength ||
    !pieces ||
    !announce
  )
    throw new Error('Incomplete v1 fixture')
  return {
    ...parsed,
    info,
    infoHash,
    infoHashBuffer,
    name,
    files,
    length,
    pieceLength,
    pieces,
    announce,
  }
}

export interface Fixture {
  contentPath?: string
  torrentPath?: string
  content?: Buffer
  torrent?: Buffer
  parsedTorrent?: Instance
  magnetURI?: string
  path?: string
  gzipPath?: string
}

export interface Fixtures {
  leaves: Fixture
  alice: Fixture
  folder: Fixture
  numbers: Fixture
  lotsOfNumbers: Fixture
  bunny: Fixture
  sintel: Fixture
  leavesMetadata: Fixture
  corrupt: Fixture
  blocklist: { path: string; gzipPath: string }
}

export const fixtures = {
  leaves: {
    contentPath: path.join(__dirname, '../data', 'Leaves of Grass by Walt Whitman.epub'),
    torrentPath: path.join(__dirname, '../data', 'leaves.torrent'),
    content: fs.readFileSync(
      path.join(__dirname, '../data', 'Leaves of Grass by Walt Whitman.epub')
    ),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'leaves.torrent')),
    get parsedTorrent() {
      return parseFixture(fs.readFileSync(path.join(__dirname, '../data', 'leaves.torrent')))
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(fs.readFileSync(path.join(__dirname, '../data', 'leaves.torrent')))
      )
    },
  },

  alice: {
    contentPath: path.join(__dirname, '../data', 'alice.txt'),
    torrentPath: path.join(__dirname, '../data', 'alice.torrent'),
    content: fs.readFileSync(path.join(__dirname, '../data', 'alice.txt')),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'alice.torrent')),
    get parsedTorrent() {
      return parseFixture(fs.readFileSync(path.join(__dirname, '../data', 'alice.torrent')))
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(fs.readFileSync(path.join(__dirname, '../data', 'alice.torrent')))
      )
    },
  },

  folder: {
    contentPath: path.join(__dirname, '../data', 'folder'),
    torrentPath: path.join(__dirname, '../data', 'folder.torrent'),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'folder.torrent')),
    get parsedTorrent() {
      return parseFixture(fs.readFileSync(path.join(__dirname, '../data', 'folder.torrent')))
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(fs.readFileSync(path.join(__dirname, '../data', 'folder.torrent')))
      )
    },
  },

  numbers: {
    contentPath: path.join(__dirname, '../data', 'numbers'),
    torrentPath: path.join(__dirname, '../data', 'numbers.torrent'),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'numbers.torrent')),
    get parsedTorrent() {
      return parseFixture(fs.readFileSync(path.join(__dirname, '../data', 'numbers.torrent')))
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(fs.readFileSync(path.join(__dirname, '../data', 'numbers.torrent')))
      )
    },
  },

  lotsOfNumbers: {
    contentPath: path.join(__dirname, '../data', 'lots-of-numbers'),
    torrentPath: path.join(__dirname, '../data', 'lots-of-numbers.torrent'),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'lots-of-numbers.torrent')),
    get parsedTorrent() {
      return parseFixture(
        fs.readFileSync(path.join(__dirname, '../data', 'lots-of-numbers.torrent'))
      )
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(
          fs.readFileSync(path.join(__dirname, '../data', 'lots-of-numbers.torrent'))
        )
      )
    },
  },

  bunny: {
    torrentPath: path.join(__dirname, '../data', 'bunny.torrent'),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'bunny.torrent')),
    get parsedTorrent() {
      return parseFixture(fs.readFileSync(path.join(__dirname, '../data', 'bunny.torrent')))
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(fs.readFileSync(path.join(__dirname, '../data', 'bunny.torrent')))
      )
    },
  },

  sintel: {
    torrentPath: path.join(__dirname, '../data', 'sintel.torrent'),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'sintel.torrent')),
    get parsedTorrent() {
      return parseFixture(fs.readFileSync(path.join(__dirname, '../data', 'sintel.torrent')))
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(fs.readFileSync(path.join(__dirname, '../data', 'sintel.torrent')))
      )
    },
  },

  leavesMetadata: {
    contentPath: path.join(__dirname, '../data', 'Leaves of Grass by Walt Whitman.epub'),
    torrentPath: path.join(__dirname, '../data', 'leaves-metadata.torrent'),
    content: fs.readFileSync(
      path.join(__dirname, '../data', 'Leaves of Grass by Walt Whitman.epub')
    ),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'leaves-metadata.torrent')),
    get parsedTorrent() {
      return parseFixture(
        fs.readFileSync(path.join(__dirname, '../data', 'leaves-metadata.torrent'))
      )
    },
    get magnetURI() {
      return toMagnetURI(
        parseTorrentSync(
          fs.readFileSync(path.join(__dirname, '../data', 'leaves-metadata.torrent'))
        )
      )
    },
  },

  corrupt: {
    torrentPath: path.join(__dirname, '../data', 'corrupt.torrent'),
    torrent: fs.readFileSync(path.join(__dirname, '../data', 'corrupt.torrent')),
  },

  blocklist: {
    path: path.join(__dirname, '../data', 'blocklist.txt'),
    gzipPath: path.join(__dirname, '../data', 'blocklist.txt.gz'),
  },
} satisfies Fixtures
