import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

const loader = JSON.parse(readFileSync(new URL('./loader/package.json', import.meta.url)))
const names = Object.keys(loader.optionalDependencies)
const archives = [...names, loader.name].map((name) => {
  const target = (name === loader.name ? names[0] : name).split('/native-')[1]
  const file = name.slice(1).replace('/', '-') + '-' + loader.version + '.tgz'
  const path = join(process.argv[2], 'npm-' + target, file)
  const manifest = JSON.parse(execFileSync('tar', ['-xOf', path, 'package/package.json']))
  if (manifest.name !== name || manifest.version !== loader.version)
    throw new Error('Unexpected artifact ' + path)
  const integrity = 'sha512-' + createHash('sha512').update(readFileSync(path)).digest('base64')
  return { name, path, integrity }
})

for (const { name, path, integrity } of archives) {
  const response = await fetch(
    'https://registry.npmjs.org/' + name.replace('/', '%2f') + '/' + loader.version
  )
  if (response.ok) {
    if ((await response.json()).dist.integrity !== integrity)
      throw new Error('Published bytes differ for ' + name)
    console.log('Already published', name, loader.version)
    continue
  }
  if (response.status !== 404) throw new Error('Registry returned ' + response.status)
  execFileSync('npm', ['publish', path, '--access', 'public', '--ignore-scripts', '--provenance'], {
    stdio: 'inherit',
  })
}
