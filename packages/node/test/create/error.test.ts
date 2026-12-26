import { expect, test } from 'vitest'
import { createTorrent } from '@z-torrent/node/create'

test('error handling', () => {
  expect(() => createTorrent(null as never, () => {})).toThrow()
  expect(() => createTorrent(undefined as never, () => {})).toThrow()
  expect(() => createTorrent([null] as never, () => {})).toThrow()
  expect(() => createTorrent([undefined] as never, () => {})).toThrow()
  expect(() => createTorrent([null, undefined] as never, () => {})).toThrow()
})

test('a progress failure stops hashing and reports a single error', async (): Promise<void> => {
  const failure = new Error('progress failed')
  let progress = 0
  let completions = 0
  const error = await new Promise<Error | null>((resolve) => {
    createTorrent(
      new Uint8Array(16 * 16384),
      {
        name: 'data.bin',
        pieceLength: 16384,
        onProgress(): void {
          progress++
          throw failure
        },
      },
      (err: Error | null) => {
        completions++
        resolve(err)
      }
    )
  })
  expect(error).toBe(failure)
  expect(progress).toBe(1)
  expect(completions).toBe(1)
})
