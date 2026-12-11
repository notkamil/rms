import { useEffect, useState, type FormEvent } from 'react'
import { t, type MessageKey } from './i18n'
import { EventExportDelivery, type Delivery } from './EventExportDelivery'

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
type Columns = Partial<Record<Field, string>>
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

function Setup({ contestId, csrfToken, onDraftCleared, onEnabled }: Props & { onEnabled: (status: Delivery) => void }) {
  const [columns, setColumns] = useState<Columns>({})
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

  async function apply() {
    if (busy || !preview || preview.problems.length || !window.confirm(t('eventExportConfirm', { sheet: preview.sheet.title }))) return
    setBusy(true)
    setError('')
    try {
      const response = await fetch(`/api/admin/contests/${contestId}/event-export/apply`, {
        method: 'POST',
        headers: { 'X-CSRF-Token': csrfToken, 'Content-Type': 'application/json' },
        body: JSON.stringify({ columns, digest: preview.digest }),
      })
      if (response.status === 409) {
        setPreview(null)
        setError(t('eventExportChanged'))
      } else if (response.ok) {
        const result = await response.json() as { columns: Record<string, string> }
        onEnabled({ columns: result.columns, pending: preview.team_count, paused: [], blocked: false })
      } else throw new Error(`HTTP ${response.status}`)
    } catch {
      setPreview(null)
      setError(t('eventExportApplyFailed'))
    } finally { setBusy(false) }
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
      <button type="button" disabled={busy && !!preview} onClick={onDraftCleared}>{t('cancel')}</button>
    </div>
    {preview && <PreviewDetails preview={preview} />}
    {preview && !preview.problems.length && <button type="button" disabled={busy} onClick={() => void apply()}>
      {t('eventExportEnable')}
    </button>}
  </form>
}

export function EventExport(props: Props) {
  const [open, setOpen] = useState(false)
  const [enabled, setEnabled] = useState<Delivery | null>()
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let active = true
    void fetch(`/api/admin/contests/${props.contestId}/event-export`, { cache: 'no-store' })
      .then(async (response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`)
        const status = await response.json() as Delivery | { columns: null }
        if (active) setEnabled(status.columns === null ? null : status)
      })
      .catch(() => { if (active) setFailed(true) })
    return () => { active = false }
  }, [props.contestId])

  function close() {
    setOpen(false)
    props.onDraftCleared()
  }

  return <section className="settings-general event-export" aria-label={t('eventExportTitle')}>
    <h2>{t('eventExportTitle')}</h2>
    {failed && <p className="error">{t('eventExportStatusFailed')}</p>}
    {enabled && <>
      <p>{t('eventExportEnabled')}</p>
      <ul>{(Object.keys(enabled.columns) as Field[]).map((field) => <li key={field}>{t(fields[field])} — {enabled.columns[field]}</li>)}</ul>
      <EventExportDelivery contestId={props.contestId} csrfToken={props.csrfToken} initial={enabled} />
    </>}
    {enabled === null && <>
      <p>{t('eventExportOff')}</p>
      {open ? <Setup {...props} onDraftCleared={close} onEnabled={(status) => { setEnabled(status); close() }} />
        : <button type="button" onClick={() => setOpen(true)}>{t('eventExportSetup')}</button>}
    </>}
  </section>
}
