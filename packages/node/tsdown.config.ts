import { defineConfig } from 'tsdown'

export default defineConfig({
  entry: ['src/index.ts', 'src/native.ts'],
  platform: 'node',
  format: 'esm',
  sourcemap: true,
  dts: true,
  deps: {
    neverBundle: ['utp-native', 'node-datachannel', 'webrtc-polyfill'],
  },
  hash: false,
  outputOptions: { chunkFileNames: 'shared-[name].js' },
  fixedExtension: false,
})
