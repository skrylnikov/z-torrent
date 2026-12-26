import assert from 'node:assert/strict'
import { createRequire } from 'node:module'

const { chromium } = createRequire(new URL('../../packages/browser/package.json', import.meta.url))(
  '@playwright/test'
)
const { ZT_TEST_ADDRESS: address, ZT_TEST_PASSWORD: password } = process.env
assert(/^127\.0\.0\.1:\d+$/.test(address) && password, 'Run extensions/media_smoke.py --chromium')
const origin = 'http://' + address
const browser = await chromium.launch()
try {
  const page = await browser.newPage({ locale: 'en-US' })
  page.setDefaultTimeout(20000)
  await page.goto(origin)
  await page.locator('input[type=password]').fill(password)
  await page.getByText('Sign in', { exact: true }).click()
  await page.getByTitle('Movies', { exact: true }).click()
  const card = page.getByTitle('sample.webm')
  await card.waitFor()
  const hint = page.waitForResponse(
    (response) => response.url() === origin + '/api/media/duration' && response.status() === 204
  )
  await page.evaluate(() => {
    const stats = { stalls: 0 }
    window.playbackTest = stats
    document.addEventListener(
      'click',
      () => {
        stats.start = performance.now()
      },
      { once: true, capture: true }
    )
    document.addEventListener(
      'loadstart',
      (event) => {
        const video = event.target
        if (!(video instanceof HTMLVideoElement)) return
        video.requestVideoFrameCallback((now) => {
          stats.firstMs = now - stats.start
        })
        video.addEventListener('waiting', () => {
          if (stats.firstMs && !video.seeking && !stats.seeking) stats.stalls++
        })
      },
      true
    )
  })
  await card.click()
  await page.waitForFunction(() => window.playbackTest.firstMs > 0)
  const queue = await page.request.get(origin + '/api/torrents', {
    headers: { Authorization: 'Bearer ' + password },
  })
  const movie = (await queue.json()).rows.find((row) => row.name === 'sample.webm')
  assert(movie && !movie.finished, 'Expected first frame before the download finished')
  assert(Math.abs((await hint).request().postDataJSON().seconds - 20) < 1)
  await page.locator('video').evaluate((video) => {
    const stats = window.playbackTest
    stats.seeking = true
    const start = performance.now()
    const frame = (now, info) => {
      if (info.mediaTime < 16) return video.requestVideoFrameCallback(frame)
      stats.seekMs = now - start
      stats.seeking = false
    }
    video.requestVideoFrameCallback(frame)
    video.currentTime = 16
  })
  await page.waitForFunction(
    () => window.playbackTest.seekMs > 0 && document.querySelector('video').currentTime >= 18
  )
  console.log(
    await page.evaluate(() => {
      const { firstMs, seekMs, stalls } = window.playbackTest
      return { firstMs: Math.round(firstMs), seekMs: Math.round(seekMs), stalls }
    })
  )
  await page.getByTitle('Close player', { exact: true }).click()
  await page.locator('video').waitFor({ state: 'detached' })
} finally {
  await browser.close()
}
