import { parseUpdateSource } from './update.js'
import type { Instance, TorrentFeed } from './types.js'

function link(dict: Record<string, unknown>, key: string): string | null {
  const raw = dict[key]
  if (raw === undefined) return null
  if (!(raw instanceof Uint8Array) || raw.length > 8192) throw new Error('Invalid feed link')
  const uri = new TextDecoder('utf-8', { fatal: true }).decode(raw)
  if (!uri.startsWith('magnet:?')) throw new Error('Invalid feed magnet')
  const params = new URL(uri).searchParams
  if (key === 'bep46 source') {
    if (!parseUpdateSource(uri)) throw new Error('Invalid BEP 46 feed source')
  } else if (
    !params
      .getAll('xt')
      .some((value) =>
        /^urn:(?:btih:(?:[0-9a-f]{40}|[a-z2-7]{32})|btmh:1220[0-9a-f]{64})$/i.test(value)
      )
  ) {
    throw new Error('Missing feed magnet hash')
  }
  return uri
}

export function parseFeed(raw: unknown, torrent: Instance): TorrentFeed {
  if (
    !raw ||
    typeof raw !== 'object' ||
    Array.isArray(raw) ||
    raw instanceof Uint8Array ||
    (!torrent.info?.files && torrent.version !== 'v2')
  )
    throw new Error('Expected multi-file BEP 49 feed')
  const dict = raw as Record<string, unknown>
  if (dict['archive'] !== undefined && dict['archive'] !== 1)
    throw new Error('Invalid archive flag')
  const archive = dict['archive'] === 1
  const source = link(dict, 'bep46 source')
  const prev = link(dict, 'prev')
  if (archive && (source || prev))
    throw new Error('Archive cannot have source or previous revision')
  const items: number[] = []
  let index = 0
  for (const file of torrent.files!) {
    if (file.attr?.includes('p')) continue
    if (file.path === torrent.name) throw new Error('Expected multi-file BEP 49 feed')
    if (file.path === torrent.name + '/' + file.name) {
      if (!file.attributes?.sha1 || file.attributes.symlink)
        throw new Error('Feed item requires a regular file with SHA-1')
      items.push(index)
    }
    index++
  }
  return { items, archive, source, prev, archive_next: link(dict, 'archive next') }
}
