import { defineConfig } from 'tsdown'
import { resolve, dirname } from 'path'
import { fileURLToPath } from 'url'
import { createRequire } from 'node:module'

const __dirname = dirname(fileURLToPath(import.meta.url))
const require = createRequire(import.meta.url)

const dgramPath = resolve(__dirname, 'src/polyfills/empty-dgram.js')
const streamPath = require.resolve('stream-browserify')

export default defineConfig({
  entry: {
    'z-torrent.min': 'src/index.ts',
  },
  platform: 'browser',
  target: 'es2022',
  format: 'esm',
  sourcemap: true,
  minify: true,
  dts: false,
  outDir: 'dist',
  hash: false,
  clean: false,
  outputOptions: {
    codeSplitting: false,
  },
  plugins: [
    {
      name: 'browser-node-stubs',
      resolveId(source: string): string | null {
        return source === 'ws' || source === 'node:fs'
          ? resolve(__dirname, 'src/polyfills/empty-node.js')
          : null
      },
    },
  ],
  resolve: {
    alias: {
      dgram: dgramPath,
      stream: streamPath,
    },
  },
  deps: {
    alwaysBundle: [/.*/],
    onlyBundle: false,
    neverBundle: ['node-datachannel'],
  },
  define: {
    global: 'globalThis',
    'process.browser': 'true',
  },
})
