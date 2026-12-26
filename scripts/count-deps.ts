import { execFileSync } from 'node:child_process'

interface Dependency {
  dependencies?: Record<string, Dependency>
  devDependencies?: Record<string, Dependency>
  optionalDependencies?: Record<string, Dependency>
}

function count(deps: Record<string, Dependency>): number {
  const names = new Set<string>()
  function visit(entries: Record<string, Dependency>): void {
    for (const [name, entry] of Object.entries(entries)) {
      names.add(name)
      visit({ ...entry.dependencies, ...entry.optionalDependencies })
    }
  }
  visit(deps)
  return names.size
}

const output = execFileSync(
  'pnpm',
  ['--filter', './packages/*', 'list', '--depth', 'Infinity', '--json'],
  {
    cwd: new URL('../', import.meta.url),
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
  }
)
const packages = JSON.parse(output) as Array<Dependency & { name: string }>
console.log('Package | Dependencies (total) | Dev-dependencies (total)')
console.log('--------|----------------------|--------------------------')
for (const pkg of packages) {
  const prod = count({ ...pkg.dependencies, ...pkg.optionalDependencies })
  console.log([pkg.name, prod, count(pkg.devDependencies ?? {})].join(' | '))
}
