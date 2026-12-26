import { validateManifest, type ZTManifest } from '@z-torrent/core/manifest'

interface TorrentFile {
  name: string
  path: string
  length: number
  done: boolean
  select(priority?: number): void
  blob(): Promise<Blob>
}

interface TorrentLike {
  files: TorrentFile[]
}

export async function parseManifest(torrent: TorrentLike): Promise<ZTManifest | null> {
  const manifestFile = torrent.files.find((f) => f.name === 'zt-manifest.json')
  if (!manifestFile) return null

  try {
    const blob = await manifestFile.blob()
    const text = await blob.text()
    return validateManifest(JSON.parse(text))
  } catch {
    return null
  }
}
