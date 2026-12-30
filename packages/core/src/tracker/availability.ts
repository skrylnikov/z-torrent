export interface Availability {
  seeds: number
  webrtc: number
}

/** Ask one tracker about up to 256 public swarms. This discloses the supplied hashes. */
export async function getAvailability(
  tracker: string,
  hashes: readonly string[],
  signal: AbortSignal = AbortSignal.timeout(10000)
): Promise<Record<string, Availability>> {
  const url = new URL(tracker)
  if (
    !/^https?:$/.test(url.protocol) ||
    url.username ||
    url.password ||
    url.search ||
    url.hash ||
    !['/', '/announce', '/v1/availability'].includes(url.pathname)
  )
    throw new Error('Expected a public HTTP(S) tracker URL')
  const ids = [...new Set(hashes)]
  if (
    !ids.length ||
    ids.length > 256 ||
    ids.some((id) => !/^[a-f0-9]{40}(?:[a-f0-9]{24})?$/i.test(id))
  )
    throw new Error('Expected 1–256 public v1 or v2 info hashes')
  url.pathname = '/v1/availability'
  const response = await fetch(url, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(ids),
    credentials: 'omit',
    redirect: 'error',
    signal,
  })
  if (!response.ok) throw new Error(`Availability request failed (${response.status})`)
  const data = (await response.json()) as Record<string, Availability>
  const result: Record<string, Availability> = {}
  for (const id of ids) {
    const row = data?.[id]
    if (
      !row ||
      !Number.isSafeInteger(row.seeds) ||
      !Number.isSafeInteger(row.webrtc) ||
      row.webrtc < 0 ||
      row.webrtc > row.seeds
    )
      throw new Error('Invalid availability response')
    result[id] = { seeds: row.seeds, webrtc: row.webrtc }
  }
  return result
}
