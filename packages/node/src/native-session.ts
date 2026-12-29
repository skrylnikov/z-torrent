import { existsSync } from 'node:fs'
import { createRequire } from 'node:module'
import { resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

type Request = { op: string; [key: string]: unknown }

const requireAddon = createRequire(import.meta.url)

function resolveAddon(override?: string): string {
  const path = override ?? process.env['ZTORRENT_NODE_ADDON']
  if (path) return resolve(path)
  const root = fileURLToPath(new URL('../../../', import.meta.url))
  const local = resolve(root, 'native/dist/ztorrent.node')
  if (
    fileURLToPath(import.meta.url).startsWith(resolve(root, 'packages/node') + sep) &&
    existsSync(local)
  )
    return local
  let loader: string
  try {
    loader = requireAddon.resolve('@z-torrent/native')
  } catch (cause) {
    if ((cause as { code?: string }).code !== 'MODULE_NOT_FOUND') throw cause
    throw new Error(
      'Install @z-torrent/native alongside @z-torrent/node, build with make -C native node in the workspace or set ZTORRENT_NODE_ADDON.',
      { cause }
    )
  }
  return (requireAddon(loader) as { addonPath: string }).addonPath
}

interface Binding {
  abiVersion?: number
  open(config: Buffer): Promise<object>
  call(handle: object, command: Buffer, payload: Buffer, timeout: number): Promise<Buffer>
  subscribe(handle: object, wake: () => void): void
  cancel(handle: object): void
  close(handle: object): Promise<void>
}

/** Low-level native session. One binding handle owns one Rust runtime. */
export class NativeSession {
  readonly #pending = new Set<Promise<Buffer>>()
  #closing?: Promise<void>

  private constructor(
    private readonly binding: Binding,
    private readonly handle: object
  ) {}

  /** Accepts the native session's JSON configuration, including an absolute root. */
  static async open(config: Record<string, unknown>, addonPath?: string): Promise<NativeSession> {
    const location = resolveAddon(addonPath)
    let binding: Binding
    try {
      binding = requireAddon(location) as Binding
    } catch (cause) {
      throw new Error(
        'Cannot load ' + location + '. Run make -C native node or set ZTORRENT_NODE_ADDON.',
        { cause }
      )
    }
    if ((binding.abiVersion ?? 1) !== 1 || typeof binding.subscribe !== 'function')
      throw new Error('Incompatible Z-Torrent native ABI at ' + location + '. Expected ABI 1.')
    const handle = await binding.open(Buffer.from(JSON.stringify({ ...config, engine: 'native' })))
    return new NativeSession(binding, handle)
  }

  /** Dispatch a command. read, feed_item, metainfo and resolve return binary data. */
  async call<T = unknown>(
    request: Request,
    payload: Uint8Array = new Uint8Array(0),
    timeout = 30000
  ): Promise<T> {
    if (this.#closing) throw new Error('Native session is closed')
    if (!Number.isInteger(timeout) || timeout <= 0 || timeout > 0xffffffff)
      throw new RangeError('Invalid native timeout')
    const input = Buffer.from(payload.buffer, payload.byteOffset, payload.byteLength)
    const result = this.binding.call(
      this.handle,
      Buffer.from(JSON.stringify(request)),
      input,
      timeout
    )
    this.#pending.add(result)
    try {
      const bytes = await result
      return ['metainfo', 'resolve', 'read', 'feed_item'].includes(request.op)
        ? (bytes as T)
        : (JSON.parse(bytes.toString()) as T)
    } finally {
      this.#pending.delete(result)
    }
  }

  /** Register one coalesced wakeup for events and traffic until close. Read events by cursor. */
  subscribe(wake: () => void): void {
    if (this.#closing) throw new Error('Native session is closed')
    this.binding.subscribe(this.handle, wake)
  }

  /** Interrupt pending operations and wait for native shutdown. Safe to repeat. */
  close(): Promise<void> {
    if (!this.#closing) {
      this.binding.cancel(this.handle)
      this.#closing = Promise.allSettled(this.#pending).then(() => this.binding.close(this.handle))
    }
    return this.#closing
  }
}
