import { useCallback, useEffect, useState } from 'react'
import { displayTime, INITIAL_DISPLAY_OFFSET_MINUTES } from './displayTime'
import { t } from './i18n'

type CheckinProjection = {
  status: string
  comment: string
  materials: [string, string][]
  metadata: [string, string] | null
}

type CheckinConflict = {
  id: string
  contest_id: string
  team_id: string
  team_number: string
  created_at: string
  registration_version: number
  desired_version: number
  delivered_version: number
  previous_projection: CheckinProjection | null
  observed_projection: CheckinProjection
  desired_projection: CheckinProjection
  can_apply_manual: boolean
  manual_block_reason: string | null
  manual_conversion_preview: { free_comment: string; received_materials: string[] } | null
}

type Resolution = 'keep_postgresql' | 'apply_manual'
type ProjectionRow = { key: string; label: string; previous: string; observed: string; desired: string }

function projectionRows(conflict: CheckinConflict): ProjectionRow[] {
  const { previous_projection: previous, observed_projection: observed, desired_projection: desired } = conflict
  const materialKeys = new Set([...(previous?.materials ?? []), ...observed.materials, ...desired.materials].map(([key]) => key))
  const value = (projection: CheckinProjection | null, key: string): string => {
    if (!projection) return '—'
    if (key === 'status') return projection.status || '—'
    if (key === 'comment') return projection.comment || '—'
    if (key === 'updated') return projection.metadata?.[0] || '—'
    if (key === 'author') return projection.metadata?.[1] || '—'
    return projection.materials.find(([name]) => name === key)?.[1] || '—'
  }
  const fields = [
    ['status', 'Status'], ['comment', 'Comment'],
    ...[...materialKeys].sort().map((key): [string, string] => [key, `Material · ${key}`]),
    ['updated', 'Last updated'], ['author', 'By whom'],
  ]
  return fields.map(([key, label]) => ({
    key, label, previous: value(previous, key), observed: value(observed, key), desired: value(desired, key),
  }))
}

function resolutionError(reason: string | undefined): string {
  switch (reason) {
    case 'stale_sheet_projection':
    case 'stale_registration_version':
    case 'stale_desired_version':
    case 'stale_confirmed_projection': return t('checkinConflictStale')
    case 'conflict_already_resolved': return t('checkinConflictAlreadyResolved')
    case 'manual_conversion_unsafe': return t('checkinConflictUnsafeChanged')
    default: return t('checkinConflictResolveFailed')
  }
}

export function CheckinDiscrepancies({ csrfToken, displayOffsetMinutes = INITIAL_DISPLAY_OFFSET_MINUTES, contestId,
  autoLoad = false, refreshKey, onCountChange, onResolved }: {
  csrfToken: string; displayOffsetMinutes?: number; contestId?: string
  autoLoad?: boolean; refreshKey?: number; onCountChange?: (count: number | null) => void; onResolved?: () => void
}) {
  const [items, setItems] = useState<CheckinConflict[] | null>(null)
  const [selected, setSelected] = useState<CheckinConflict | null>(null)
  const [loading, setLoading] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')

  const load = useCallback(async () => {
    setLoading(true)
    try {
      const response = await fetch('/api/admin/checkin-conflicts')
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const loaded = await response.json() as CheckinConflict[]
      const visible = contestId ? loaded.filter((item) => item.contest_id === contestId) : loaded
      setItems(visible)
      onCountChange?.(visible.length)
      setError('')
    } catch {
      setItems(null)
      onCountChange?.(null)
      setError(t('checkinConflictLoadFailed'))
    }
    finally { setLoading(false) }
  }, [contestId, onCountChange])

  useEffect(() => { if (autoLoad) void load() }, [autoLoad, load, refreshKey])

  async function open(id: string) {
    setLoading(true)
    try {
      const response = await fetch(`/api/admin/checkin-conflicts/${encodeURIComponent(id)}`)
      if (response.status === 404) {
        setSelected(null)
        return
      }
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setSelected(await response.json() as CheckinConflict)
      setError('')
      setMessage('')
    } catch { setError(t('checkinConflictLoadFailed')) }
    finally { setLoading(false) }
  }

  async function resolve(resolution: Resolution) {
    if (!selected || saving || (resolution === 'apply_manual' && (!selected.can_apply_manual || !selected.manual_conversion_preview))) return
    if (!window.confirm(resolution === 'keep_postgresql' ? t('checkinConflictKeepConfirm') : t('checkinConflictApplyConfirm'))) return
    setSaving(true)
    setError('')
    setMessage('')
    try {
      const response = await fetch(`/api/admin/checkin-conflicts/${encodeURIComponent(selected.id)}/resolve`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify({
          resolution,
          expected_registration_version: selected.registration_version,
          expected_desired_version: selected.desired_version,
          expected_observed_projection: selected.observed_projection,
        }),
      })
      if (!response.ok) {
        if (response.status === 404) {
          setSelected(null)
          await load()
          throw new Error(t('checkinConflictAlreadyResolved'))
        }
        if (response.status === 409 || response.status === 422) {
          const result = await response.json() as { reason?: string }
          if (response.status === 409 || result.reason === 'manual_conversion_unsafe') {
            await open(selected.id)
            await load()
          }
          throw new Error(resolutionError(result.reason))
        }
        throw new Error('failed')
      }
      const result = await response.json() as { outcome?: string }
      if (result.outcome !== 'accepted') throw new Error('failed')
      setSelected(null)
      setMessage(t('checkinConflictResolved'))
      await load()
      onResolved?.()
    } catch (cause) {
      setError(cause instanceof Error && cause.message !== 'failed' ? cause.message : t('checkinConflictResolveFailed'))
    } finally { setSaving(false) }
  }

  const rows = selected ? projectionRows(selected) : []
  const time = (value: string) => displayTime(Date.parse(value), displayOffsetMinutes)

  return <section className="checkin-conflicts" aria-label={t('unresolvedConflicts')}>
    <h3>{t('unresolvedConflicts')}</h3>
    {!autoLoad && <button type="button" onClick={() => void load()} disabled={loading || saving}>{t('checkinConflictLoad')}</button>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && <p role="status">{message}</p>}
    {items && (items.length === 0 ? <p>{t('noConflicts')}</p> : <ul>{items.map((item) => <li key={item.id}>
      <button type="button" disabled={loading || saving} onClick={() => void open(item.id)}>
        {t('checkinConflictSummary', { team: item.team_number, time: time(item.created_at) })}
      </button>
    </li>)}</ul>)}
    {selected && <div className="checkin-conflict-detail">
      <h4>{t('checkinConflictTeam', { team: selected.team_number })}</h4>
      <p>{t('checkinConflictVersions', { registration: selected.registration_version, delivered: selected.delivered_version, desired: selected.desired_version })}</p>
      <p>{t('conflictId', { id: selected.id })} · {t('registrationConflictContestId', { id: selected.contest_id })}</p>
      <p>{t('checkinConflictUnknownEditor')}</p>
      {!selected.previous_projection && <p>{t('checkinConflictNoPrevious')}</p>}
      <div className="table-scroll"><table className="conflict-table"><thead><tr>
        <th>{t('conflictField')}</th><th>{t('previousVersion')}</th><th>{t('observedVersion')}</th><th>{t('desiredVersion')}</th>
      </tr></thead><tbody>{rows.map((row) => <tr key={row.key} className={row.observed !== row.desired || row.observed !== row.previous ? 'conflict-different' : ''}>
        <th scope="row">{row.label}</th><td>{row.previous}</td><td>{row.observed}</td><td>{row.desired}</td>
      </tr>)}</tbody></table></div>
      <div className="checkin-conflict-actions">
        <div className="preview"><h5>{t('checkinConflictKeepTitle')}</h5><p>{t('checkinConflictKeepDescription')}</p>
          <button type="button" disabled={saving || loading} onClick={() => void resolve('keep_postgresql')}>{t('checkinConflictKeep')}</button>
        </div>
        <div className="preview"><h5>{t('checkinConflictApplyTitle')}</h5>
          {selected.can_apply_manual && selected.manual_conversion_preview ? <>
            <p>{t('checkinConflictPreviewComment', { comment: selected.manual_conversion_preview.free_comment || '—' })}</p>
            <p>{t('checkinConflictPreviewMaterials', { materials: selected.manual_conversion_preview.received_materials.join(', ') || '—' })}</p>
          </> : <p>{t('checkinConflictUnsafe', { reason: selected.manual_block_reason || t('unknown') })}</p>}
          <button type="button" disabled={saving || loading || !selected.can_apply_manual || !selected.manual_conversion_preview}
            onClick={() => void resolve('apply_manual')}>{t('checkinConflictApply')}</button>
        </div>
      </div>
    </div>}
  </section>
}
