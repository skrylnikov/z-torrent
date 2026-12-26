import { defineConfig } from 'tsdown'

export default defineConfig({
  entry: {
    index: 'src/index.ts',
    tracker: 'src/tracker.ts',
  },
  platform: 'browser',
  format: 'esm',
  sourcemap: true,
  minify: false,
  dts: true,
  outDir: 'dist',
  hash: false,
  fixedExtension: false,
  outputOptions: { chunkFileNames: 'shared-[name].js' },
  clean: true,
  deps: {
    neverBundle: ['node-datachannel'],
  },
  define: {
    global: 'globalThis',
  },
})
