import { defineConfig } from 'tsdown'

import pkg from './package.json' with { type: 'json' }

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
    onlyBundle: ['@thaunknown/simple-peer', 'webrtc-polyfill', 'err-code'],
    onlyImport: Object.keys(pkg.dependencies),
  },
  define: {
    global: 'globalThis',
    // Keep the browser WebRTC shim importable during SSR.
    self: 'globalThis',
  },
})
