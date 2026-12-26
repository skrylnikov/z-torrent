const { readFileSync } = require('node:fs')

const { optionalDependencies } = require('./package.json')

function linuxRuntime() {
  const report = process.report.getReport()
  if (!report.header.glibcVersionRuntime && !report.sharedObjects?.length) {
    // Some musl builds omit shared objects from the diagnostic report.
    report.sharedObjects = readFileSync('/proc/self/maps', 'utf8').split('\n')
  }
  return report
}

module.exports = function platformPackage(os, arch, report) {
  let target = os + '-' + arch
  if (os === 'linux') {
    report ??= linuxRuntime()
    if (report?.header?.glibcVersionRuntime) target += '-gnu'
    else if (report?.sharedObjects?.some((name) => /(?:ld-musl-|libc\.musl-)/.test(name)))
      target += '-musl'
    else throw new Error('Z-Torrent could not identify the Linux C library')
  }
  const name = '@z-torrent/native-' + target
  if (!Object.hasOwn(optionalDependencies, name))
    throw new Error('Unsupported Z-Torrent native platform: ' + target)
  return name
}
