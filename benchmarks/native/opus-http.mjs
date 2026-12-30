import { createRequire } from 'node:module'
import { createInterface } from 'node:readline'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const browser = await chromium.launch()
try {
  const page = await browser.newPage()
  const ranges = []
  page.on('request', (request) => ranges.push(request.headers().range))
  console.log('ready')
  for await (const url of createInterface({ input: process.stdin })) {
    ranges.length = 0
    await page.evaluate(async (url) => {
      const audio = new Audio()
      audio.muted = true
      audio.src = url
      try {
        await Promise.race([
          audio.play(),
          new Promise((_, reject) => setTimeout(() => reject(new Error('Audio timeout')), 30000)),
        ])
      } finally {
        audio.pause()
        audio.removeAttribute('src')
        audio.load()
      }
    }, url)
    console.log(JSON.stringify(ranges))
  }
} finally {
  await browser.close()
}
