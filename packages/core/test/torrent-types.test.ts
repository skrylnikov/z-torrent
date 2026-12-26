import { expectTypeOf, test } from 'vitest'

import type { Torrent } from '../src/index.js'
import type Wire from '../src/protocol/index.js'
import type { Piece } from '../src/utils/piece.js'

test('torrent state keeps verified pieces nullable and wire events typed', (): void => {
  expectTypeOf<Torrent['pieces'][number]>().toEqualTypeOf<Piece | null>()
  expectTypeOf<Torrent['wires'][number]>().not.toBeAny()
  expectTypeOf<Torrent['wires'][number]>().toExtend<Wire>()
  expectTypeOf<Torrent['wires'][number]['downloadSpeed']>().returns.toBeNumber()
})

test('load accepts byte streams and lazy sources but rejects missing streams', (): void => {
  type Input = Parameters<Torrent['load']>[0]
  expectTypeOf<AsyncIterable<Uint8Array>>().toExtend<Input>()
  expectTypeOf<Array<() => Iterable<Uint8Array>>>().toExtend<Input>()
  expectTypeOf<undefined[]>().not.toExtend<Input>()
  expectTypeOf<AsyncIterable<string>>().not.toExtend<Input>()
})

test('peer transports require lifecycle methods and explicit discovery sources', (): void => {
  type Connection = NonNullable<import('../src/lib/peer.js').Peer['conn']>
  expectTypeOf<Connection>().not.toBeAny()
  expectTypeOf<{ destroy(): void }>().not.toExtend<Connection>()
  expectTypeOf<Parameters<Torrent['addPeer']>[1]>().toEqualTypeOf<
    'manual' | 'tracker' | 'dht' | 'lsd' | 'ut_pex' | undefined
  >()
})
