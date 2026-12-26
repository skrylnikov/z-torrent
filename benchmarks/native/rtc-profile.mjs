import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { SourceMap } from 'node:module'
import { basename, dirname, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../', import.meta.url))
const bundle = resolve(root, 'packages/browser/dist/z-torrent.min.js')
const maps = new Map()

// The standalone bundle maps to the core package's JS, which maps to TypeScript.
function location(frame) {
  if (!frame.url.endsWith('/client.js')) return frame.functionName || '(anonymous)'
  let file = bundle
  let line = frame.lineNumber
  let column = frame.columnNumber
  for (let depth = 0; depth < 2; depth++) {
    if (!maps.has(file))
      maps.set(file, new SourceMap(JSON.parse(readFileSync(file + '.map', 'utf8'))))
    const entry = maps.get(file).findEntry(line, column)
    if (!entry.originalSource) break
    file = resolve(dirname(file), entry.originalSource)
    line = entry.originalLine
    column = entry.originalColumn
    if (!file.startsWith(resolve(root, 'packages/core/dist') + '/')) break
  }
  return (
    (file.includes('/node_modules/') ? file.split('/node_modules/').at(-1) : relative(root, file)) +
    ':' +
    (line + 1)
  )
}

function summarize(path) {
  const { nodes, samples, startTime, endTime } = JSON.parse(readFileSync(path, 'utf8'))
  assert(samples.length && endTime > startTime)
  const byId = new Map(nodes.map((n) => [n.id, n]))
  const parents = new Map()
  for (const n of nodes) for (const child of n.children ?? []) parents.set(child, n.id)
  const counts = new Map()
  for (const id of samples) counts.set(id, (counts.get(id) ?? 0) + 1)
  const self = new Map()
  for (const [id, count] of counts) {
    const frame = byId.get(id).callFrame
    let label = location(frame)
    if (!frame.url && !label.startsWith('(')) {
      let parent = parents.get(id)
      while (parent !== undefined) {
        const caller = byId.get(parent).callFrame
        if (caller.url.endsWith('/client.js')) {
          label += ' ← ' + location(caller)
          break
        }
        parent = parents.get(parent)
      }
    }
    self.set(label, (self.get(label) ?? 0) + count)
  }
  return {
    file: basename(path),
    durationMs: (endTime - startTime) / 1000,
    samples: samples.length,
    self: Object.fromEntries([...self].sort((a, b) => b[1] - a[1])),
  }
}
assert(process.argv.length > 2, 'Pass one or more .cpuprofile files')
for (const path of process.argv.slice(2)) console.log(JSON.stringify(summarize(path)))
