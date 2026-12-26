import { handleFetch } from './worker-server.js'

const sw = self as unknown as ServiceWorkerGlobalScope

sw.addEventListener('install', (event: ExtendableEvent) => {
  event.waitUntil(sw.skipWaiting())
})

sw.addEventListener('fetch', (event: FetchEvent) => {
  const res = handleFetch(event)
  if (res) event.respondWith(res)
})

sw.addEventListener('activate', (event: ExtendableEvent) => {
  event.waitUntil(sw.clients.claim())
})
