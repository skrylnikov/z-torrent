import { concat } from 'uint8-util'

type ByteIterable = Iterable<Uint8Array> | AsyncIterable<Uint8Array>
export type ByteStream = ByteIterable | (() => ByteIterable)

/** Read streams in order, opening each source only when needed. */
export async function* joinStreams(streams: ByteStream[]): AsyncGenerator<Uint8Array> {
  for (const stream of streams) yield* typeof stream === 'function' ? stream() : stream
}

/** Split a byte stream into pieces without padding the last piece. */
export async function* pieceBlocks(
  stream: AsyncIterable<Uint8Array>,
  size: number
): AsyncGenerator<Uint8Array<ArrayBuffer>> {
  if (!Number.isSafeInteger(size) || size <= 0) throw new Error('Invalid piece length')
  let parts: Uint8Array[] = []
  let used = 0
  for await (const chunk of stream) {
    for (let offset = 0; offset < chunk.length;) {
      const length = Math.min(size - used, chunk.length - offset)
      parts.push(chunk.subarray(offset, offset + length))
      offset += length
      used += length
      if (used === size) {
        yield concat(parts, size)
        parts = []
        used = 0
      }
    }
  }
  if (used) yield concat(parts, used)
}
