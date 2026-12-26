import { tr } from '../../language.js'
import { bytes } from '../../bytes.js'
import { ratio, type Traffic } from '../../traffic.js'

export function Statistics({ totals, samples }: { totals: Traffic; samples: Traffic[] }) {
  return (
    <div className="traffic">
      <h1>{tr('Статистика', 'Statistics')}</h1>
      <div className="metrics">
        {[tr('Скачано', 'Downloaded'), tr('Отдано', 'Uploaded'), tr('Рейтинг', 'Ratio')].map(
          (name, i) => (
            <div key={name}>
              {name}
              <strong>{i === 2 ? ratio(totals) : bytes(totals[i === 0 ? 0 : 1])}</strong>
            </div>
          )
        )}
      </div>
      <small>
        {tr(
          'За всё время · Рейтинг равен отношению отданного к скачанному',
          'All time · Ratio is uploaded data divided by downloaded data'
        )}
      </small>
      {[tr('↓ Загрузка', '↓ Download'), tr('↑ Раздача', '↑ Upload')].map((label, i) => {
        const values = samples.map((pair) => pair[i === 0 ? 0 : 1])
        const peak = Math.max(0, ...values)
        return (
          <section key={label} style={{ color: i ? '#108469' : 'var(--accent)' }}>
            <b>{label}</b>
            <strong>
              {bytes(values.at(-1) ?? 0)}
              {tr('/с', '/s')}
            </strong>
            <div className="histogram">
              {values.map((v, j) => (
                <div
                  key={j}
                  title={
                    bytes(v) +
                    tr('/с · ', '/s · ') +
                    (values.length - j - 1) +
                    tr(' с назад', ' s ago')
                  }
                  style={{ height: (100 * v) / (peak || 1) + '%' }}
                />
              ))}
            </div>
            <div className="axis">
              <span>{tr('60 с назад', '60 s ago')}</span>
              {tr('Пик', 'Peak')} {bytes(peak)}
              {tr('/с', '/s')}
              <span>{tr('Сейчас', 'Now')}</span>
            </div>
          </section>
        )
      })}
    </div>
  )
}
