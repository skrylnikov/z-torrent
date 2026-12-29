import { defineConfig } from 'tsdown'

export default defineConfig({
  entry: ['src/index.ts'],
  platform: 'neutral',
  format: 'esm',
  fixedExtension: false,
  minify: true,
  dts: true,
  deps: {
    onlyBundle: ['zod'],
    dts: { alwaysBundle: ['zod'] },
  },
})
