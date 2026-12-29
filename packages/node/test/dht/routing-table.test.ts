import { expect, test, vi } from 'vitest'

import { RoutingTable } from '../../src/dht/routing-table.js'

function contact(byte: number, port = 6881) {
  return { id: Buffer.from([byte]), host: '127.0.0.1', port }
}

test('split only the local bucket and ping old contacts before replacing them', () => {
  const table = new RoutingTable(Buffer.of(0), 2, 1)
  const ping = vi.fn()
  table.on('ping', ping)
  table.add(contact(128)).add(contact(129)).add(contact(1)).add(contact(2))
  table.add(contact(128, 6882)).add(contact(130))
  expect(ping).toHaveBeenCalledExactlyOnceWith([contact(129)], contact(130))
  expect(table.get(Buffer.of(130))).toBeNull()
  expect(table.count()).toBe(4)
  table.remove(Buffer.of(129)).add(contact(130))
  expect(table.closest(Buffer.of(128), 2)).toEqual([contact(128, 6882), contact(130)])
  expect(() => table.add({ ...contact(1), id: Buffer.alloc(2) })).toThrow()
})

test('compare low bits of long XOR distances and split through the final bit', () => {
  const id = Buffer.alloc(20, 255)
  const neighbor = Buffer.from(id)
  neighbor[19] = 254
  const table = new RoutingTable(id, 1)
  table.add({ ...contact(0), id }).add({ ...contact(1), id: neighbor })
  expect(table.closest(Buffer.alloc(20), 1)[0]?.id).toEqual(neighbor)
  expect(table.closest(id, 1)[0]?.id).toEqual(id)
})
