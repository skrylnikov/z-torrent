import { parse } from '@z-torrent/core/parse'
import { expect, test } from 'vitest'

import { torrentFixtures } from './fixtures/index.ts'

test('exception thrown when torrent file is missing `name` field', async () => {
  await expect(parse.decode(torrentFixtures.corrupt.torrent)).rejects.toBeInstanceOf(Error)
})
