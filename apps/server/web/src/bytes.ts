import { tr } from './language.js'

export function bytes(n: number): string {
  if (!n) return tr('0 Б', '0 B')
  const i = Math.min(4, Math.floor(Math.log(n) / Math.log(1024)))
  return (
    (n / 1024 ** i).toFixed(1) +
    ' ' +
    [tr('Б', 'B'), tr('КиБ', 'KiB'), tr('МиБ', 'MiB'), tr('ГиБ', 'GiB'), tr('ТиБ', 'TiB')][i]
  )
}
