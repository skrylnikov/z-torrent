import { expect, test } from 'vitest'
import Protocol, {
  type ProtocolExtensions,
  type ProtocolExtendedHandshake,
} from '@z-torrent/core/protocol'
class BaseExtension {
  declare name: string
  onHandshake(_hash: string, _peer: string, _extensions: ProtocolExtensions): void {}
  onExtendedHandshake(_handshake: ProtocolExtendedHandshake): void {}
  onMessage(_message: Uint8Array): void {}
}

test('Extension.prototype.name', () => {
  const wire = new Protocol()

  class NoNameExtension {}
  expect(() => {
    wire.use(NoNameExtension as typeof BaseExtension)
  }).toThrow()

  class NamedExtension extends BaseExtension {}
  NamedExtension.prototype.name = 'named_extension'
  expect(() => {
    wire.use(NamedExtension)
  }).not.toThrow()
})

test('Extension.onHandshake', () => {
  return new Promise<void>((resolve, reject) => {
    class TestExtension extends BaseExtension {}
    TestExtension.prototype.name = 'test_extension'
    TestExtension.prototype.onHandshake = (
      infoHash: string,
      peerId: string,
      _extensions: ProtocolExtensions
    ) => {
      expect(Buffer.from(infoHash, 'hex').length).toBe(20)
      expect(Buffer.from(infoHash, 'hex').toString()).toBe('01234567890123456789')
      expect(Buffer.from(peerId, 'hex').length).toBe(20)
      expect(Buffer.from(peerId, 'hex').toString()).toBe('12345678901234567890')
      resolve()
    }

    const wire = new Protocol()
    wire.on('error', (err: Error) => reject(err))
    wire.pipe(wire)

    wire.use(TestExtension)

    wire.handshake(Buffer.from('01234567890123456789'), Buffer.from('12345678901234567890'))
  })
})

test('Extension.onExtendedHandshake', () => {
  return new Promise<void>((resolve, reject) => {
    class TestExtension extends BaseExtension {
      constructor(wire: Protocol) {
        super()
        wire.extendedHandshake = {
          hello: 'world!',
        }
      }

      override onExtendedHandshake(handshake: ProtocolExtendedHandshake) {
        expect(handshake.m?.['test_extension']).toBeTruthy()
        expect(Buffer.from(handshake['hello'] as Uint8Array).toString()).toBe('world!')
        resolve()
      }
    }

    TestExtension.prototype.name = 'test_extension'

    const wire = new Protocol()
    wire.on('error', (err: Error) => reject(err))
    wire.pipe(wire)

    wire.once('handshake', (infoHash: string, peerId: string, extensions: ProtocolExtensions) => {
      expect(extensions.extended).toBe(true)
    })

    wire.use(TestExtension)

    wire.handshake(
      '3031323334353637383930313233343536373839',
      '3132333435363738393031323334353637383930'
    )
  })
})

test('Extension.onMessage', () => {
  return new Promise<void>((resolve, reject) => {
    class TestExtension extends BaseExtension {
      wire: Protocol
      constructor(wire: Protocol) {
        super()
        this.wire = wire
      }

      override onMessage(message: Uint8Array) {
        expect(Buffer.from(message).toString()).toBe('hello world!')
        resolve()
      }
    }

    TestExtension.prototype.name = 'test_extension'

    const wire = new Protocol()
    wire.on('error', (err: Error) => reject(err))
    wire.pipe(wire)

    wire.use(TestExtension)

    wire.handshake(
      '3031323334353637383930313233343536373839',
      '3132333435363738393031323334353637383930'
    )

    wire.once('extended', () => {
      wire.extended('test_extension', Buffer.from('hello world!'))
    })
  })
})
