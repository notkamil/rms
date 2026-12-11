import { useState, type FormEvent } from 'react'
import { t, type MessageKey } from './i18n'

const fields = {
  HALL_ADMITTED: 'eventExportAdmission',
  HALL_ADMITTED_AT: 'eventExportTime',
  HALL_ADMITTED_BY: 'eventExportAuthor',
  DISQUALIFIED: 'eventExportBan',
  DISQUALIFICATION_REASON: 'eventExportReason',
} as const
const checkinLabels: Record<string, MessageKey> = {
  number: 'fieldNumber', univ: 'fieldUniv', team: 'fieldTeam', con1: 'fieldCon1',
  con2: 'fieldCon2', con3: 'fieldCon3', organizer_comment: 'fieldOrganizerComment',
  registration_status: 'fieldRegistrationStatus', registration_comment: 'fieldRegistrationComment',
  last_updated: 'fieldLastUpdated', by_whom: 'fieldByWhom', material_columns: 'materials',
}
const messages = {
  occupied: 'eventExportOccupied',
  merged: 'eventExportMerged',
  overlap: 'eventExportOverlap',
  invalid_header: 'eventExportHeader',
  invalid_team: 'eventExportTeam',
  too_wide: 'eventExportWidth',
} as const

type Field = keyof typeof fields
type Preview = {
  sheet: { title: string; gid: number; spreadsheet_id: string }
  checkin: Record<string, string | string[] | null>
  team_count: number
  columns: Array<{ field: Field; header: string; column: string; create: boolean }>
  problems: Array<{ code: keyof typeof messages; target: string }>
  digest: string
}
type Props = { contestId: string; csrfToken: string; onDraftCleared: () => void }

function PreviewDetails({ preview }: { preview: Preview }) {
  const { sheet, checkin, columns, problems, team_count } = preview
  const url = `https://docs.google.com/spreadsheets/d/${sheet.spreadsheet_id}/edit#gid=${sheet.gid}`
  return <div className="preview">
    <a href={url} target="_blank" rel="noreferrer">{sheet.title}</a>
    <p>{team_count === 1 ? t('eventExportOneTeam') : t('eventExportTeams', { count: team_count })}</p>
    {problems.length > 0 && <ul className="error" role="alert">
      {problems.map(({ code, target }, i) => <li key={i}>{t(messages[code], { target })}</li>)}
    </ul>}
    <h3>{t('eventExportProposed')}</h3>
    <ul>{columns.map(({ field, header, column, create }) => <li key={field}>
      {t(create ? 'eventExportNew' : 'eventExportExisting', { field: t(fields[field]), column, header })}
    </li>)}</ul>
    <h3>{t('eventExportCheckin')}</h3>
    <ul>{Object.entries(checkinLabels).map(([key, label]) => {
      const value = checkin[key]
      return value?.length ? <li key={key}>{t(label)} — {Array.isArray(value) ? value.join(', ') : value}</li> : null
    })}</ul>
  </div>
}

function Setup({ contestId, csrfToken, onDraftCleared }: Props) {
  const [columns, setColumns] = useState<Partial<Record<Field, string>>>({})
  const [preview, setPreview] = useState<Preview | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const selection = Object.values(columns)
  const valid = selection.length > 0 && selection.every((value) => value.trim())

  function change(field: Field, value?: string) {
    const next = { ...columns }
    if (value === undefined) delete next[field]
    else next[field] = value
    setColumns(next)
    setPreview(null)
    setError('')
  }

  async function review(event: FormEvent) {
    event.preventDefault()
    if (busy || !valid) return
    setBusy(true)
    setPreview(null)
    setError('')
    try {
      const response = await fetch(`/api/admin/contests/${contestId}/event-export/preview`, {
        method: 'POST',
        headers: { 'X-CSRF-Token': csrfToken, 'Content-Type': 'application/json' },
        body: JSON.stringify({ columns }),
      })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setPreview(await response.json() as Preview)
    } catch { setError(t('eventExportFailed')) }
    finally { setBusy(false) }
  }

  return <form onSubmit={review}>
    <p>{t('eventExportHint')}</p>
    {(Object.keys(fields) as Field[]).map((field) => {
      const label = t(fields[field])
      const checked = columns[field] !== undefined
      return <div key={field} className="material-row">
        <label className="material-row">
          <input type="checkbox" checked={checked} disabled={busy}
            onChange={(event) => change(field, event.target.checked ? field : undefined)} />
          {label}
        </label>
        {checked && <input aria-label={t('eventExportColumn', { field: label })} value={columns[field]}
          disabled={busy} onChange={(event) => change(field, event.target.value)} />}
      </div>
    })}
    {columns.DISQUALIFICATION_REASON !== undefined && <strong>{t('eventExportVisibility')}</strong>}
    {error && <div role="alert" className="error">{error}</div>}
    <div>
      <button type="submit" disabled={busy || !valid}>{t(busy ? 'eventExportLoading' : 'eventExportPreview')}</button>
      <button type="button" onClick={onDraftCleared}>{t('cancel')}</button>
    </div>
    {preview && <PreviewDetails preview={preview} />}
  </form>
}

export function EventExport(props: Props) {
  const [open, setOpen] = useState(false)
  return <section className="settings-general" aria-label={t('eventExportTitle')}>
    <h2>{t('eventExportTitle')}</h2>
    <p>{t('eventExportOff')}</p>
    {open ? <Setup {...props} onDraftCleared={() => { setOpen(false); props.onDraftCleared() }} />
      : <button type="button" onClick={() => setOpen(true)}>{t('eventExportSetup')}</button>}
  </section>
}
