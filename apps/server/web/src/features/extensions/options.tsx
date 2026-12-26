import { Button, Checkbox, Switch } from '@mantine/core'
import { useState } from 'react'
import { tr } from '../../language.js'

import type { Package } from './types.js'

export function Cleaner({
  pkg,
  busy,
  save,
}: {
  pkg: Package
  busy: boolean
  save: (options: object) => Promise<void>
}): React.JSX.Element {
  const { rule } = pkg.options
  const [ratio, setRatio] = useState((rule.ratio / 100).toFixed(2))
  const [ratioEnabled, toggleRatio] = useState(rule.ratio_enabled)
  const [hoursEnabled, toggleHours] = useState(rule.hours_enabled)
  const [hours, setHours] = useState(rule.hours.toString())
  const [any, setAny] = useState(rule.any)
  const [automatic, setAutomatic] = useState(pkg.options.automatic)
  const [files, setFiles] = useState(rule.files)
  const r = ratio.trim().replace(',', '.')
  const h = hours.trim()
  const ratioValid = /^\d+(?:\.\d{1,2})?$/.test(r) && Number(r) > 0 && Number(r) <= 10000
  const hoursValid = /^\d+$/.test(h) && Number(h) > 0 && Number(h) <= 876000
  const valid =
    (ratioEnabled || hoursEnabled) && (!ratioEnabled || ratioValid) && (!hoursEnabled || hoursValid)
  const apply = (): void => {
    if (
      (files || automatic) &&
      !confirm(
        files
          ? tr(
              'При автоочистке файлы подходящих торрентов будут безвозвратно удалены. Подтвердить настройку?',
              'Automatic cleanup permanently deletes matching files. Confirm this setting?'
            )
          : tr(
              'Автоматически удалять подходящие торренты из списка?',
              'Automatically remove matching torrents from the list?'
            )
      )
    )
      return
    void save({
      automatic,
      confirmed: files,
      rule: {
        ratio: ratioValid ? Math.round(Number(r) * 100) : rule.ratio,
        ratio_enabled: ratioEnabled,
        hours: hoursValid ? Number(h) : rule.hours,
        hours_enabled: hoursEnabled,
        any,
        files,
      },
    })
  }
  return (
    <div className="extension-options">
      <p>
        {tr(
          'Только полностью скачанные торренты. Выберите условия очистки.',
          'Only fully downloaded torrents. Select cleanup rules.'
        )}
      </p>
      <div className="setting">
        <Checkbox
          checked={ratioEnabled}
          onChange={(e) => toggleRatio(e.currentTarget.checked)}
          label={tr('Рейтинг ≥', 'Ratio ≥')}
        />
        <input
          aria-label={tr('Минимальный рейтинг', 'Minimum ratio')}
          style={{ width: 96 }}
          inputMode="decimal"
          disabled={!ratioEnabled}
          value={ratio}
          onChange={(e) => setRatio(e.target.value)}
        />
      </div>
      <div className="setting">
        <Checkbox
          checked={hoursEnabled}
          onChange={(e) => toggleHours(e.currentTarget.checked)}
          label={tr('Часы раздачи ≥', 'Seed hours ≥')}
        />
        <input
          aria-label={tr('Минимум часов раздачи', 'Minimum seed hours')}
          style={{ width: 96 }}
          inputMode="numeric"
          disabled={!hoursEnabled}
          value={hours}
          onChange={(e) => setHours(e.target.value)}
        />
      </div>
      <Checkbox
        my="xs"
        disabled={!hoursEnabled || !ratioEnabled}
        checked={any}
        onChange={(e) => setAny(e.currentTarget.checked)}
        label={tr('Любое условие (по умолчанию все)', 'Match any rule (default: all)')}
      />
      <Checkbox
        my="xs"
        checked={files}
        onChange={(e) => setFiles(e.currentTarget.checked)}
        label={tr('Удалять файлы с диска', 'Delete files from disk')}
      />
      <Checkbox
        my="xs"
        checked={automatic}
        disabled={!pkg.enabled}
        onChange={(e) => setAutomatic(e.currentTarget.checked)}
        label={tr('Применять автоматически', 'Apply automatically')}
      />
      {!valid && (
        <p role="alert">
          {!hoursEnabled && !ratioEnabled
            ? tr('Выберите хотя бы одно условие', 'Select at least one rule')
            : tr(
                'Укажите рейтинг 0,01–10000 или часы 1–876000',
                'Set ratio 0.01–10000 or hours 1–876000'
              )}
        </p>
      )}
      <div className="setting">
        <span>
          {pkg.options.automatic
            ? tr('Автоочистка активна', 'Automatic cleanup active')
            : tr('Предпросмотр', 'Preview')}
        </span>
        <Button size="xs" type="button" disabled={busy || !valid} onClick={apply}>
          {tr('Сохранить', 'Save')}
        </Button>
      </div>
    </div>
  )
}

export function Options({
  pkg,
  busy,
  save,
}: {
  pkg: Package
  busy: boolean
  save: (options: object) => Promise<void>
}): React.JSX.Element {
  const [port, change] = useState(String(pkg.port))
  const configure = (writable: boolean, remove: boolean, value = pkg.port): Promise<void> =>
    save({ port: value, writable, delete: remove })
  return (
    <>
      <div className="setting">
        <label htmlFor={pkg.id}>{tr('Порт RPC', 'RPC port')}</label>
        <input
          id={pkg.id}
          type="number"
          value={port}
          onChange={(event) => change(event.target.value)}
        />
        <Button
          type="button"
          size="compact-xs"
          variant="subtle"
          disabled={
            busy ||
            Number(port) === pkg.port ||
            !/^\d+$/.test(port) ||
            Number(port) < 1024 ||
            Number(port) > 65535
          }
          onClick={() => void configure(pkg.writable, pkg.delete, Number(port))}
        >
          {tr('Сохранить', 'Save')}
        </Button>
      </div>
      {pkg.can_write && (
        <div className="setting">
          <span>{tr('Управление загрузками', 'Manage downloads')}</span>
          <Switch
            aria-label={tr('Управление загрузками', 'Manage downloads')}
            size="sm"
            checked={pkg.writable}
            disabled={busy}
            onChange={(e) => void configure(e.currentTarget.checked, false)}
          />
        </div>
      )}
      {pkg.can_delete && pkg.writable && (
        <div className="setting">
          <span>{tr('Разрешить удаление файлов с диска', 'Allow deleting files from disk')}</span>
          <Switch
            aria-label={tr('Разрешить удаление файлов с диска', 'Allow deleting files from disk')}
            size="sm"
            checked={pkg.delete}
            disabled={busy}
            onChange={(e) => void configure(true, e.currentTarget.checked)}
          />
        </div>
      )}
    </>
  )
}
