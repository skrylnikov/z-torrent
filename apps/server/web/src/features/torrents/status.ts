import { tr } from '../../language.js'
import type { Row } from './types.js'

export function status(r: Row): string {
  if (r.error) return tr('Ошибка', 'Error')
  if (r.queued) return tr('В очереди', 'Queued')
  if (r.paused) return tr('На паузе', 'Paused')
  if (r.finished) {
    if (r.up) return tr('Раздаётся', 'Seeding')
    if (!r.peers)
      return r.known ? tr('Нет подключений', 'No connections') : tr('Поиск пиров', 'Finding peers')
    return r.peers === r.seeds
      ? tr('Только сиды', 'Seeds only')
      : tr('Ожидание запросов', 'Awaiting requests')
  }
  if (r.down) return tr('Загрузка', 'Downloading')
  return r.peers
    ? tr('Ожидание данных', 'Waiting for data')
    : r.known
      ? tr('Подключение', 'Connecting')
      : tr('Поиск пиров', 'Finding peers')
}
