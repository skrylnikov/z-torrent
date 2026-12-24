const platformPackage = require('./platform.cjs')
const { version } = require('./package.json')
const name = platformPackage(process.platform, process.arch)

let manifest
try {
  manifest = require(name + '/package.json')
  exports.addonPath = require.resolve(name)
} catch (cause) {
  throw new Error(
    'Missing ' +
      name +
      '@' +
      version +
      '. Reinstall @z-torrent/native with optional dependencies enabled.',
    { cause }
  )
}
if (manifest.name !== name || manifest.version !== version) {
  throw new Error(
    'Expected ' + name + '@' + version + ', found ' + manifest.name + '@' + manifest.version
  )
}
