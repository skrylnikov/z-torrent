export function relayFilter(localPort, remotePort, remoteIP) {
  function redirect(description, address, port) {
    const lines = description.sdp.split('\r\n')
    const candidate = lines.find((line) => /^a=candidate:\S+ 1 udp /i.test(line))
    if (!candidate) return
    const fields = candidate.split(' ')
    fields[4] = address
    fields[5] = String(port)
    description.sdp = lines
      .filter((line) => !line.startsWith('a=candidate:') || line === candidate)
      .map((line) => (line === candidate ? fields.join(' ') : line))
      .join('\r\n')
  }
  return (_hash, request, done) => {
    for (const { offer } of request.offers ?? []) redirect(offer, remoteIP, remotePort)
    if (request.answer) redirect(request.answer, '127.0.0.1', localPort)
    done()
  }
}
