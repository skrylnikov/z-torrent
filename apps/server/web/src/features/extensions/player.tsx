import { useState } from 'react'
import { tr } from '../../language.js'

import type { ApiRequest } from '../../api.js'
import type { Playback } from './types.js'

export function Player({
  session,
  request,
  close,
}: {
  session: Playback
  request: ApiRequest
  close: () => void
}): React.JSX.Element | null {
  const { tracks, view, index } = session
  const [failed, fail] = useState(false)
  const [collapsed, collapse] = useState(false)
  const [position, select] = useState(index)
  const source = tracks[position]
  if (!source) return null
  const Media = source.mime.startsWith('video/') ? 'video' : 'audio'
  function skip(delta: number): void {
    if (position + delta < 0 || position + delta >= tracks.length) return
    fail(false)
    select(position + delta)
  }
  return (
    <div className={Media === 'audio' ? 'playback-dock sound-bar' : 'playback-dock'}>
      <div>
        <strong>{view.rows[source.row]?.label ?? source.url}</strong>
        <button title={tr('Предыдущий', 'Previous')} disabled={!position} onClick={() => skip(-1)}>
          ‹
        </button>
        <button
          title={tr('Следующий', 'Next')}
          disabled={position + 1 === tracks.length}
          onClick={() => skip(1)}
        >
          ›
        </button>
        <button
          title={collapsed ? tr('Развернуть', 'Expand') : tr('Свернуть', 'Collapse')}
          onClick={() => collapse(!collapsed)}
        >
          {collapsed ? '＋' : '−'}
        </button>
        <button title={tr('Закрыть плеер', 'Close player')} onClick={close}>
          ×
        </button>
      </div>
      <Media
        hidden={collapsed}
        key={source.url}
        src={source.url}
        controls
        playsInline
        autoPlay
        onDurationChange={(event) => {
          const seconds = event.currentTarget.duration
          if (!Number.isFinite(seconds) || seconds <= 0) return
          const token = source.url.split('/').at(-1)
          void request('media/duration', JSON.stringify({ token, seconds })).catch(() => {
            // The player can continue with the initial rate estimate.
          })
        }}
        onError={() => fail(true)}
        onEnded={() => skip(1)}
      />
      {failed && (
        <p role="alert">
          {tr(
            'Проверьте доступность файла и поддержку кодека.',
            'Check file availability and codec support.'
          )}
        </p>
      )}
    </div>
  )
}
