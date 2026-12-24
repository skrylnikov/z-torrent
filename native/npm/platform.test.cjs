const assert = require('node:assert/strict')
const test = require('node:test')
const select = require('./loader/platform.cjs')
const { optionalDependencies, version } = require('./loader/package.json')

test('each shipped target is selectable and version-locked', () => {
  const glibc = { header: { glibcVersionRuntime: '2.35' } }
  const musl = { sharedObjects: ['/lib/ld-musl-x86_64.so.1'] }
  const names = [
    select('darwin', 'arm64'),
    select('darwin', 'x64'),
    select('linux', 'arm64', glibc),
    select('linux', 'x64', glibc),
    select('linux', 'x64', musl),
  ]
  assert.deepEqual(Object.fromEntries(names.map((name) => [name, version])), optionalDependencies)
  assert.throws(() => select('linux', 'arm64', musl), /Unsupported/)
  assert.throws(() => select('linux', 'x64', {}), /identify/)
  assert.throws(() => select('win32', 'x64'), /Unsupported/)
})
