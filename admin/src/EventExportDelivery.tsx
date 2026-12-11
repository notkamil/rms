import { useState } from 'react'
import { t } from './i18n'
import { teamUrl } from './teamFilters'

type Cell = {
  stringValue?: string
  boolValue?: boolean
  numberValue?: number
  formulaValue?: string
  display?: string
  derived?: unknown
} | null
type Values = Record<string, Cell>
type Discrepancy = {
  team_id: string
  name: string
  number: string
  digest: string
  confirmed: Values | null
  observed: Values
  desired: Values
}
export type Delivery = {
  pending: number
  paused: Discrepancy[]
  blocked: boolean
  columns: Record<string, string>
}

function value(cell: Cell) {
  if (cell == null) return t('eventExportEmpty')
  if (cell.formulaValue != null) return t('eventExportFormula', { formula: cell.formulaValue })
  if (cell.boolValue != null) return cell.boolValue ? 'TRUE' : 'FALSE'
  if (cell.stringValue != null) return JSON.stringify(cell.stringValue)
  if (cell.numberValue != null) return String(cell.numberValue)
  return cell.display || JSON.stringify(cell.derived)
}

export function EventExportDelivery({ contestId, csrfToken, initial }: {
  contestId: string; csrfToken: string; initial: Delivery
}) {
  const [status, setStatus] = useState(initial)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const path = `/api/admin/contests/${contestId}/event-export`

  async function update(entry?: Discrepancy) {
    if (busy || (entry && !window.confirm(t('eventExportRestoreConfirm', { number: entry.number })))) return
    setBusy(true)
    setError('')
    try {
      if (entry) {
        const result = await fetch(`${path}/${entry.team_id}/restore`, {
          method: 'POST',
          headers: { 'X-CSRF-Token': csrfToken, 'Content-Type': 'application/json' },
          body: JSON.stringify({ confirmed: true, digest: entry.digest }),
        })
        if (result.status === 409) setError(t('eventExportReviewAgain'))
        else if (result.status === 422) setError(t('eventExportUnsafe'))
        else if (!result.ok) throw new Error(`HTTP ${result.status}`)
      }
      const response = await fetch(path, { cache: 'no-store' })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setStatus(await response.json() as Delivery)
    } catch { setError(t(entry ? 'eventExportRestoreFailed' : 'eventExportStatusFailed')) }
    finally { setBusy(false) }
  }

  return <>
    <div className="material-row">
      <strong>{t('eventExportCounts', { pending: status.pending, paused: status.paused.length })}</strong>
      <button type="button" disabled={busy} onClick={() => void update()}>{t('eventExportRefresh')}</button>
    </div>
    {status.blocked && <div className="error">{t('eventExportBlocked')}</div>}
    {status.paused.length > 0 && <p>{t('eventExportPaused')}</p>}
    {error && <div role="alert" className="error">{error}</div>}
    {status.paused.map((entry) => <article key={entry.team_id}>
      <h3><a href={teamUrl(contestId, {}, entry.team_id)}>{entry.number} {entry.name}</a></h3>
      <div className="table-scroll">
        <table>
          <thead><tr>
            <th scope="col">{t('eventExportHeading')}</th>
            <th scope="col">{t('eventExportConfirmed')}</th>
            <th scope="col">{t('eventExportObserved')}</th>
            <th scope="col">{t('eventExportCurrent')}</th>
          </tr></thead>
          <tbody>{Object.entries(status.columns).map(([field, header]) => <tr key={field}>
            <th scope="row">{header}</th>
            <td>{entry.confirmed ? value(entry.confirmed[field]) : t('overviewSheetNoDelivery')}</td>
            <td>{value(entry.observed[field])}</td>
            <td>{value(entry.desired[field])}</td>
          </tr>)}</tbody>
        </table>
      </div>
      <button type="button" disabled={busy || status.blocked} onClick={() => void update(entry)}>
        {t('eventExportRestore', { number: entry.number })}
      </button>
    </article>)}
  </>
}
