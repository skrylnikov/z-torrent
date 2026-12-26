import { Play, RotateCw, PanelLeftOpen, PanelLeftClose } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { tr } from '../../language.js'

import type { ApiRequest } from '../../api.js'
import type { ExtensionReply, PanelView, Playback } from './types.js'
import { sectionIcons, type Slot } from './sidebar.js'

type LibraryResult = Pick<ExtensionReply, 'page' | 'more' | 'tracks'> & { panel: PanelView }
export function SectionView({
  slot,
  request,
  play,
  title,
  compact,
  toggle,
  query,
  searchBox,
  updatePlaylist,
}: {
  updatePlaylist: React.Dispatch<React.SetStateAction<Playback | undefined>>
  slot: Slot
  request: ApiRequest
  play: (next: Playback) => void
  title: string
  compact: boolean
  toggle: () => void
  query: string
  searchBox: React.ReactNode
}): React.JSX.Element {
  const kind = slot.section.view
  const Icon = sectionIcons[slot.section.icon]
  const [page, go] = useState(0)
  const [version, refresh] = useState(0)
  const [result, set] = useState<LibraryResult>()
  const [error, report] = useState('')
  const end = useRef<HTMLDivElement>(null)
  const id = slot.package
  const section = slot.section.id
  const language = tr('ru', 'en')
  useEffect(() => {
    const controller = new AbortController()
    if (page === 0) set(undefined)
    report('')
    void request(
      'extensions',
      JSON.stringify({ action: 'panel', id, section, language, page }),
      controller.signal
    )
      .then((response) => response.json() as Promise<ExtensionReply>)
      .then((reply) => {
        if (!reply.panel) throw new Error('Missing extension panel')
        const data: LibraryResult = {
          page: reply.page,
          more: reply.more,
          tracks: reply.tracks,
          panel: reply.panel,
        }
        if (controller.signal.aborted) return
        set((old) => {
          if (!old || page === 0) return data
          const existing = new Set(old.tracks.map((t) => t.url))
          const added = data.tracks
            .filter((t) => !existing.has(t.url))
            .map((t) => ({ ...t, row: t.row + old.panel.rows.length }))
          return {
            ...data,
            tracks: [...old.tracks, ...added],
            panel: { ...data.panel, rows: [...old.panel.rows, ...data.panel.rows] },
          }
        })
      })
      .catch((e) => {
        if (!controller.signal.aborted) report(String(e))
      })
    return () => controller.abort()
  }, [page, version, language, id, section])
  useEffect(() => {
    if (!end.current || !result?.more || result.page !== page || error) return
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry?.isIntersecting) go(page + 1)
      },
      { root: end.current.parentElement, rootMargin: '320px' }
    )
    observer.observe(end.current)
    return () => observer.disconnect()
  }, [page, result, error])
  useEffect(() => {
    if (!result || kind !== 'audio') return
    updatePlaylist((old) => {
      if (
        !old ||
        old.id !== id ||
        result.tracks.length <= old.tracks.length ||
        !old.tracks.every((track, i) => track.url === result.tracks[i]?.url)
      )
        return old
      return { ...old, tracks: result.tracks, view: result.panel }
    })
  }, [result, kind, id, updatePlaylist])
  const entries = result?.tracks
    .flatMap((track, index) => {
      const row = result.panel.rows[track.row]
      return row ? [{ track, index, row }] : []
    })
    .filter(({ row }) => row.label.toLowerCase().includes(query.trim().toLowerCase()))
  return (
    <>
      <header>
        <button onClick={toggle} title={tr('Боковая панель', 'Sidebar')}>
          {compact ? <PanelLeftOpen /> : <PanelLeftClose />}
        </button>
        <h1>{title}</h1>
        {searchBox}
        <button
          title={tr('Обновить', 'Refresh')}
          onClick={() => {
            go(0)
            refresh((v) => v + 1)
          }}
        >
          <RotateCw />
        </button>
      </header>
      {kind === 'panel' ? (
        <div className="section-rows">
          {error || (!result && tr('Загрузка…', 'Loading…'))}
          {result?.panel.rows.map((row, i) => (
            <div key={i}>
              <div className="setting">
                <span>{row.label}</span>
                <strong>{row.value}</strong>
              </div>
              {row.progress != null && (
                <progress aria-label={row.label} value={row.progress} max={100} />
              )}
            </div>
          ))}
        </div>
      ) : (
        <div className={'library ' + kind}>
          {error || (!result && tr('Загрузка…', 'Loading…'))}
          {entries?.length === 0 && (
            <p>
              {query
                ? tr('Нет совпадений', 'No matches')
                : tr(
                    'Добавьте торрент с медиафайлами и обновите список.',
                    'Add a media torrent and refresh the list.'
                  )}
            </p>
          )}
          {result &&
            entries?.map(({ track, row, index }) => (
              <button
                type="button"
                className="media-card"
                key={track.url}
                title={row.label}
                onClick={() => play({ id, tracks: result.tracks, view: result.panel, index })}
              >
                <span
                  className="artwork"
                  style={{
                    backgroundColor: ['#30536b', '#674655', '#385e5c', '#514e7c'][index % 4],
                  }}
                >
                  <Icon size={42} />
                  {track.has_cover && (
                    <img
                      alt=""
                      loading="lazy"
                      src={track.url + '/cover'}
                      onError={(e) => {
                        e.currentTarget.hidden = true
                      }}
                    />
                  )}
                  <span>
                    <Play size={16} fill="currentColor" />
                  </span>
                </span>
                <strong>{row.label.replace(/\.[^.]+$/, '').replaceAll('.', ' ')}</strong>
                <small>
                  {row.label.split('.').pop()?.toUpperCase()} · {row.value}
                </small>
              </button>
            ))}
          <div ref={end} className="library-end">
            {result && page > result.page && !error ? tr('Загрузка…', 'Loading…') : null}
          </div>
        </div>
      )}
    </>
  )
}
