#!/usr/bin/env node

import fs from 'node:fs'
import { parseArgs } from 'node:util'

import { createTorrent, type CreateTorrentOptions } from '../create/index.js'
import VERSION from '../version.js'
import { cliArgs, integerOption } from './args.js'

const options = {
  outfile: { type: 'string', short: 'o' },
  name: { type: 'string', short: 'n' },
  help: { type: 'boolean', short: 'h' },
  version: { type: 'boolean', short: 'v' },
  private: { type: 'boolean', default: false },
  creationDate: { type: 'string' },
  comment: { type: 'string' },
  createdBy: { type: 'string', default: 'Z-Torrent <https://github.com/skrylnikov/z-torrent>' },
  pieceLength: { type: 'string' },
  maxPieceLength: { type: 'string' },
  announce: { type: 'string', multiple: true },
  feedItem: { type: 'string', multiple: true },
  feedArchive: { type: 'boolean' },
  feedNext: { type: 'string' },
  feedPrev: { type: 'string' },
  feedSource: { type: 'string' },
  similar: { type: 'string', multiple: true },
  collections: { type: 'string', multiple: true },
  httpSeeds: { type: 'string', multiple: true },
  urlList: { type: 'string', multiple: true },
  protocolVersion: { type: 'string' },
  filterJunkFiles: { type: 'boolean' },
  sslCert: { type: 'string' },
  signer: { type: 'string' },
  signCert: { type: 'string' },
  signKey: { type: 'string' },
  updateUrl: { type: 'string' },
} as const
const {
  values,
  positionals: [infile],
} = parseArgs({
  args: cliArgs(options),
  options,
  allowPositionals: true,
  allowNegative: true,
})
const {
  outfile,
  help: showHelp,
  version,
  pieceLength,
  maxPieceLength,
  creationDate,
  protocolVersion,
  signer,
  signCert,
  signKey,
  updateUrl,
  feedItem,
  feedArchive,
  feedNext,
  feedPrev,
  feedSource,
  ...rest
} = values
const help = `usage: create-torrent <directory OR file> [OPTIONS]

Create a torrent file from a directory or file.

If an output file isn't specified with '-o', the torrent file will be
written to stdout.

-o, --outfile    Output file. If not specified, stdout is used [string]
-n, --name       Torrent name [string]
--creationDate   Creation date [Date]
--comment        Torrent comment [string]
--createdBy      Created by client [string]
--private        Private torrent? [boolean] [default: false]
--pieceLength    Piece length [number] [default: reasonable length]
--protocolVersion v1, v2 or hybrid [default: v1]
--announce       Tracker url [repeatable] [default: reasonable trackers]
--feedItem       BEP 49 root filename in publication order [repeatable]
--feedArchive    Publish an archive instead of a head [boolean]
--feedNext       Magnet for the next older archive
--feedPrev       Magnet for the previous head revision
--feedSource     BEP 46 source magnet
--similar        BEP 38 related info hash (40 hex digits) [repeatable]
--collections    BEP 38 collection identifier [repeatable]
--httpSeeds      BEP 17 HTTP seed url [repeatable]
--urlList        Web seed url [repeatable]
--signer         BEP 35 publisher ID in reverse-DNS order (org.example)
--signCert       Publisher X.509 certificate file (PEM or DER)
--signKey        Local RSA private key file (PEM), outside the payload
--updateUrl      Optional BEP 39 URL for signed v1 or hybrid torrents`

if (version) {
  console.log(VERSION)
  process.exit(0)
}

if (!infile || showHelp) {
  console.log(help)
  process.exit(0)
}

const opts: CreateTorrentOptions = rest
if (feedItem || feedArchive || feedNext || feedPrev || feedSource) {
  if (!feedItem) throw new Error('Expected --feedItem for BEP 49')
  opts.feed = { items: feedItem }
  if (feedArchive) opts.feed.archive = true
  if (feedNext !== undefined) opts.feed.archive_next = feedNext
  if (feedPrev !== undefined) opts.feed.prev = feedPrev
  if (feedSource !== undefined) opts.feed.source = feedSource
}
if ([signer, signCert, signKey, updateUrl].some((value) => value !== undefined)) {
  if (!signer || !signCert || !signKey)
    throw new Error('Signing requires --signer, --signCert and --signKey')
  opts.signing = { id: signer, certificatePath: signCert, privateKeyPath: signKey }
  if (updateUrl !== undefined) opts.signing.updateUrl = updateUrl
  if (outfile && fs.existsSync(outfile)) {
    const out = fs.statSync(outfile)
    for (const file of [signCert, signKey]) {
      const credential = fs.statSync(file)
      if (credential.dev === out.dev && credential.ino === out.ino)
        throw new Error('Refusing to overwrite publisher credentials')
    }
  }
}
if (pieceLength !== undefined) opts.pieceLength = integerOption('pieceLength', pieceLength, 1)
if (maxPieceLength !== undefined)
  opts.maxPieceLength = integerOption('maxPieceLength', maxPieceLength, 1)
if (creationDate !== undefined) {
  const date = Number(creationDate)
  opts.creationDate = Number.isFinite(date) ? date : Date.parse(creationDate)
  if (!Number.isFinite(opts.creationDate)) throw new Error('Invalid --creationDate')
}
if (protocolVersion !== undefined) {
  if (protocolVersion !== 'v1' && protocolVersion !== 'v2' && protocolVersion !== 'hybrid')
    throw new Error('Invalid --protocolVersion')
  opts.protocolVersion = protocolVersion
}

createTorrent(infile, opts, (err: Error | null, torrent?: Uint8Array) => {
  if (err) {
    console.error(err.stack)
    process.exit(1)
  } else if (outfile && torrent) {
    fs.writeFile(outfile, torrent, (writeErr: Error | null) => {
      if (writeErr) {
        console.error(writeErr.stack)
        process.exit(1)
      }
    })
  } else if (torrent) {
    process.stdout.write(torrent)
  }
})
