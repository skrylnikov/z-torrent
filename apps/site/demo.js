{
  const button = document.querySelector('.demo')
  const panel = document.querySelector('#player')
  const video = panel.querySelector('video')
  const status = panel.querySelector('[role=status]')
  const progress = panel.querySelector('progress')
  const sources = panel.querySelector('#sources')
  const rates = panel.querySelector('#rates')
  const preview = document.querySelector('.preview')
  const swarm = document.querySelector('#swarm')
  const intro = document.querySelector('.intro')
  const mode = document.querySelector('#mode')
  const links = document.querySelector('#links')
  const rows = document.querySelector('#connections')
  const totals = document.querySelector('#totals')
  let session

  function size(bytes) {
    if (bytes < 1024) return bytes + localize(' B', ' Б')
    if (bytes < 1048576) return Math.round(bytes / 1024) + localize(' KiB', ' КиБ')
    return (bytes / 1048576).toFixed(2) + localize(' MiB', ' МиБ')
  }

  function draw(peers) {
    const visible = peers.slice(0, 8)
    const key = visible.map((peer) => peer.id).join(',')
    if (links.dataset.key !== key || !links.childElementCount) {
      links.dataset.key = key
      links.innerHTML = visible
        .map(({ id, web }, index) => {
          const angle = visible.length === 1 ? -0.5 : (Math.PI * 2 * index) / visible.length
          const x = Math.round(230 + 177 * Math.cos(angle))
          const y = Math.round(119 + 80 * Math.sin(angle))
          return `<g class="node ${web ? 'server' : ''}">
          <path d="M230 119 L${x} ${y}" stroke="#a9a69c"/>
          <path class="flow down" d="M${x} ${y} Q${(230 + x) / 2 + 18 * Math.sin(angle)} ${(119 + y) / 2 - 18 * Math.cos(angle)} 230 119"/>
          <path class="flow up" d="M230 119 Q${(230 + x) / 2 - 18 * Math.sin(angle)} ${(119 + y) / 2 + 18 * Math.cos(angle)} ${x} ${y}"/>
          <circle cx="${x}" cy="${y}" r="11" fill="var(--paper)" stroke="currentColor"/>
          <circle cx="${x}" cy="${y}" r="4" fill="currentColor"/>
          <text x="${x}" y="${y + (y < 105 ? -18 : 28)}" fill="currentColor">${id}</text></g>`
        })
        .join('')
    }
    visible.forEach((peer, i) => {
      const node = links.children[i]
      node.classList.toggle('receiving', peer.down > 0)
      node.classList.toggle('sending', peer.up > 0)
    })
  }

  function monitor(torrent, signal) {
    const seed = new URL('./webseed/', location.href).href
    const started = performance.now()
    let lastPeerData = 0
    let fallback = false
    let webBytes = 0
    let peerBytes = 0
    const track = (wire) => {
      if (wire.type === 'webSeed') {
        wire.on('download', (bytes) => {
          webBytes += bytes
        })
      } else {
        wire.on('download', (bytes) => {
          peerBytes += bytes
          lastPeerData = performance.now()
          if (fallback) disconnectSeed()
        })
      }
    }
    function disconnectSeed() {
      fallback = false
      torrent.removeWebSeed(seed)
    }
    torrent.wires.forEach(track)
    torrent.on('wire', track)
    function update() {
      const now = performance.now()
      const stalled = lastPeerData ? now - lastPeerData >= 7000 : now - started >= 5000
      if (torrent.done && fallback) disconnectSeed()
      if (!torrent.done && stalled && !fallback) {
        fallback = true
        torrent.addWebSeed(seed)
      }
      const connections = new Map()
      for (const wire of torrent.wires) {
        const web = wire.type === 'webSeed'
        const id = web ? localize('Web seed', 'Веб-сид') : '#' + wire.peerId.slice(-6).toUpperCase()
        let peer = connections.get(id)
        if (!peer) {
          peer = { id, web, received: 0, sent: 0, down: 0, up: 0 }
          connections.set(id, peer)
        }
        peer.received += wire.downloaded
        peer.sent += wire.uploaded
        peer.down += wire.downloadSpeed()
        peer.up += wire.uploadSpeed()
      }
      const peers = [...connections.values()]
      const count = peers.filter((peer) => !peer.web).length
      mode.textContent = torrent.done
        ? localize('Seeding', 'Раздача')
        : fallback
          ? localize('Web seed fallback', 'Резервный веб-сид')
          : lastPeerData
            ? localize('Peer to peer', 'Напрямую от пиров')
            : count
              ? localize('Waiting for pieces…', 'Ожидание частей…')
              : localize('Looking for peers…', 'Поиск пиров…')
      sources.textContent =
        localize(count + (count === 1 ? ' peer' : ' peers'), 'Пиров: ' + count) +
        ' · ' +
        (torrent.progress * 100).toFixed(1) +
        '%'
      progress.value = torrent.progress
      rates.textContent =
        '↓ ' +
        size(torrent.downloadSpeed) +
        localize('/s   ↑ ', '/с   ↑ ') +
        size(torrent.uploadSpeed) +
        localize('/s', '/с')
      totals.textContent =
        localize('From peers ', 'От пиров ') +
        size(peerBytes) +
        localize('  ·  Web seed ', '  ·  Веб-сид ') +
        size(webBytes)
      draw(peers)
      rows.replaceChildren(
        ...peers.map((peer) => {
          const row = document.createElement('div')
          row.className = 'peer-grid ' + (peer.web ? 'server' : '')
          row.innerHTML = `<span>${peer.id}</span><span>${size(peer.down)}${localize('/s', '/с')}<small>${size(peer.received)}</small></span><span>${size(peer.up)}${localize('/s', '/с')}<small>${size(peer.sent)}</small></span>`
          return row
        })
      )
    }
    update()
    const timer = setInterval(update, 600)
    signal.addEventListener('abort', () => {
      clearInterval(timer)
      torrent.off('wire', track)
    })
  }

  function stop(message) {
    const previous = session
    session = null
    previous?.abort()
    video.removeAttribute('src')
    video.load()
    progress.value = 0
    sources.textContent = rates.textContent = ''
    document.querySelector('#demo-error').textContent = message || ''
    preview.prepend(button)
    intro.hidden = false
    swarm.hidden = true
    links.replaceChildren()
    rows.replaceChildren()
    totals.textContent = ''
    panel.hidden = true
    preview.hidden = false
    button.setAttribute('aria-expanded', 'false')
    button.querySelector('span').textContent = message
      ? localize('Retry demo', 'Повторить')
      : localize('Play Sintel', 'Смотреть Sintel')
    button.focus({ preventScroll: true })
  }

  async function start() {
    document.querySelector('#demo-error').textContent = ''
    session = new AbortController()
    const { signal } = session
    const fail = () => {
      if (!signal.aborted)
        stop(
          localize(
            'Stream unavailable. Check your connection and retry.',
            'Поток недоступен. Проверьте подключение и повторите попытку.'
          )
        )
    }
    button.querySelector('span').textContent = localize('Stop demo', 'Остановить')
    button.setAttribute('aria-expanded', 'true')
    preview.hidden = true
    panel.hidden = false
    intro.hidden = true
    swarm.hidden = false
    panel.querySelector('.movie-head').append(button)
    button.focus({ preventScroll: true })
    mode.textContent = localize('Looking for peers…', 'Поиск пиров…')
    status.textContent = localize('Connecting…', 'Подключение…')
    panel.scrollIntoView({ block: 'nearest' })
    if (!navigator.serviceWorker || !video.canPlayType('video/mp4')) {
      stop(
        localize(
          'Use a browser with service workers and MP4 support over HTTPS.',
          'Нужен браузер с поддержкой сервис-воркеров и MP4, а также соединение по HTTPS.'
        )
      )
      return
    }

    const timeout = setTimeout(fail, 45000)
    signal.addEventListener('abort', () => clearTimeout(timeout))
    try {
      const [{ ZTorrent }, response] = await Promise.all([
        import('./z-torrent.min.js?demo=1'),
        fetch('./sintel-demo.torrent', { signal }),
        navigator.serviceWorker.register('./sw.min.js?demo=1', { updateViaCache: 'none' }),
      ])
      if (!response.ok) throw new Error('Missing torrent metadata')
      const bytes = new Uint8Array(await response.arrayBuffer())
      const controller = await navigator.serviceWorker.ready
      if (signal.aborted) return
      if (!navigator.serviceWorker.controller) {
        await new Promise((resolve) =>
          navigator.serviceWorker.addEventListener('controllerchange', resolve, {
            once: true,
            signal,
          })
        )
      }
      if (signal.aborted) return
      const client = new ZTorrent()
      signal.addEventListener('abort', () => client.destroy())
      client.on('error', fail)
      client.createServer({ controller })
      client.add(bytes, (torrent) => {
        if (signal.aborted) return
        const movie = torrent.files.find((file) => file.name === 'Sintel.mp4')
        if (!movie) return fail()
        monitor(torrent, signal)
        video.addEventListener('error', fail, { signal })
        video.addEventListener('loadeddata', () => clearTimeout(timeout), { signal })
        for (const [event, label] of Object.entries({
          playing: localize('Playing', 'Воспроизведение'),
          waiting: localize('Buffering…', 'Буферизация…'),
          pause: localize('Paused', 'Пауза'),
          ended: localize('Ended', 'Завершено'),
        })) {
          video.addEventListener(
            event,
            () => {
              status.textContent = label
            },
            { signal }
          )
        }
        status.textContent = localize('Buffering…', 'Буферизация…')
        video.muted = true
        movie.streamTo(video)
        video.play().catch((error) => {
          if (signal.aborted || error.name === 'AbortError') return
          if (error.name === 'NotAllowedError')
            status.textContent = localize('Press play', 'Нажмите кнопку воспроизведения')
          else fail()
        })
      })
    } catch {
      fail()
    }
  }

  button.addEventListener('click', () => (session ? stop() : start()))
  window.addEventListener('pagehide', () => {
    if (session) stop()
  })
}
