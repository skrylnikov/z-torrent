import { Progress } from '@mantine/core'
import { Pause, Play, X } from 'lucide-react'

import { bytes } from '../../bytes.js'
import { tr } from '../../language.js'
import { status } from './status.js'
import type { Row } from './types.js'

export function TorrentRow({
  row: r,
  active,
  accent,
  showFiles,
  select,
  act,
  setRemove,
}: {
  row: Row
  active: boolean
  accent: string
  showFiles: (files: boolean) => void
  select: (id: string) => void
  act: (path: string) => Promise<void>
  setRemove: (row: Row) => void
}): React.JSX.Element {
  const percent = r.finished ? 100 : (100 * r.done) / Math.max(1, r.size)
  return (
    <article className={active ? 'active' : ''}>
      <div
        role="button"
        tabIndex={0}
        className="details"
        onDoubleClick={() => {
          showFiles(true)
          select(r.id)
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') select(r.id)
        }}
        onClick={() => {
          showFiles(false)
          select(r.id)
        }}
      >
        <div className="line">
          <strong title={r.name}>{r.name}</strong>
          <span
            style={{
              color: r.error ? '#b22d29' : r.paused || (!r.peers && !r.known) ? '#596678' : accent,
            }}
          >
            {status(r)}
          </span>
        </div>
        <div className="stats">
          <strong>
            {!r.finished && percent.toFixed(1) + '% · ' + bytes(r.done) + tr(' из ', ' of ')}
            {bytes(r.size)}
          </strong>
          {!r.paused && (
            <span>
              {tr('Пиры', 'Peers')} {r.peers} {tr('· Сиды', '· Seeds')} {r.seeds}
            </span>
          )}
          <span>
            ↓ {bytes(r.down)}
            {tr('/с', '/s')}
          </span>
          <span>
            ↑ {bytes(r.up)}
            {tr('/с', '/s')}
          </span>
        </div>
        <Progress size={3} color={r.paused ? 'gray' : accent} value={percent} />
        {r.error && <p role="alert">{r.error}</p>}
      </div>
      <button
        title={r.paused ? tr('Продолжить', 'Resume') : tr('Пауза', 'Pause')}
        onClick={() => void act(r.id + (r.paused ? '/resume' : '/pause'))}
      >
        {r.paused ? <Play /> : <Pause />}
      </button>
      <button title={tr('Убрать', 'Remove')} onClick={() => setRemove(r)}>
        <X />
      </button>
    </article>
  )
}
