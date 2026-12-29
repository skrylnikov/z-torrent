import { NativeClient, type NativeClientOptions } from './native-client.js'

export {
  NativeClient,
  type NativeClientOptions,
  type NativeOptions,
  type DhtPublication,
} from './native-client.js'
export { NativeSession } from './native-session.js'
export { NativeTorrent } from './native-torrent.js'
export { NativeFile } from './native-file.js'
export type { TorrentClient, ClientFile, ClientTorrent } from './shared-client.js'

/** Create a Rust client without loading the JavaScript engine. */
export function createClient(
  options: NativeClientOptions & { engine?: 'rust' } = {}
): NativeClient {
  const { engine = 'rust', ...opts } = options
  if (engine !== 'rust') throw new Error('The native entry point only supports Rust')
  return new NativeClient(opts)
}
