import { useState } from 'react'
import { BadgeStatusIcon } from './BadgeIcons'
import { type BadgeRequest } from './badgeTypes'
import { t } from './i18n'

type Attempt = { id: string; expected_version: number; status: string }

export function BadgeStatusEditor({ request, csrfToken, onClose, onSaved, onRefresh }: {
  request: BadgeRequest; csrfToken: string; onClose: () => void; onSaved: () => void; onRefresh: () => void
}) {
  const [baseVersion, setBaseVersion] = useState(request.version)
  const [selected, setSelected] = useState('')
  const [pending, setPending] = useState<Attempt | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const stale = request.version !== baseVersion
  const available = request.delivery === 'delivered' && !request.cancellation_queued
    && request.status === request.intended_status

  async function save() {
    if (busy || !csrfToken || (!pending && (!selected || stale || !available))) return
    const attempt = pending ?? { id: crypto.randomUUID(), expected_version: baseVersion, status: selected }
    setPending(attempt); setBusy(true); setError('')
    try {
      const response = await fetch(`/api/admin/badges/requests/${encodeURIComponent(request.id)}/status`, {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify(attempt),
      })
      if (response.status === 409) {
        setPending(null); setError(t('badgeStatusConflict')); onRefresh(); return
      }
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setPending(null)
      onSaved()
    } catch (caught) { setError(`${t('badgeStatusFailed')} ${String(caught)}`) }
    finally { setBusy(false) }
  }

  function choice(status: string) {
    const current = request.status === status
    return <button key={status} type="button" className={`badge-status-choice${current ? ' current' : ''}${selected === status ? ' selected' : ''}`}
      aria-label={current ? `${status}, ${t('badgeCurrentStatus').toLowerCase()}` : status}
      aria-pressed={selected === status} disabled={busy || !!pending || !available || stale || current}
      onClick={() => { setSelected(status); setError('') }}><BadgeStatusIcon status={status} />{status}{current && <small>{t('badgeCurrent')}</small>}</button>
  }
  const arrow = <div className="badge-status-arrow" aria-hidden="true">↓</div>
  return <section className="badge-status-editor" aria-label={t('badgeStatusDiagram')}>
    <h2>{t('badgeStatusDiagram')}</h2>
    <p>{t('badgeCurrentStatus')}: <strong>{request.status}</strong></p>
    <p>{t('badgeNewStatus')}: <strong>{selected || t('badgeNotSelected')}</strong></p>
    {!available && <p className="badge-form-help" role="status">{t('badgeStatusWaitDelivery')}</p>}
    {stale && <div role="alert" className="team-update-banner"><span>{t('badgeStatusNewData')}</span>
      {!pending && <button type="button" onClick={() => { setBaseVersion(request.version); setSelected(''); setError('') }}>{t('teamLoadLatest')}</button>}</div>}
    {error && <p role="alert" className="error">{error}</p>}
    <div className="badge-status-diagram">
      {choice('Pending')}{arrow}
      <div className="badge-status-choice-group"><div>{choice('Accepted')}<span>{t('badgeOr')}</span>{choice('Rejected')}</div><small>{t('badgeAcceptedCaption')}</small></div>
      {arrow}{choice('Printed')}{arrow}
      <div className="badge-status-choice-group"><div>{choice('Sent to desk')}<span>{t('badgeOr')}</span>{choice('Awaiting pickup')}</div><small>{t('badgeRoutesCaption')}</small></div>
      {arrow}{choice('At desk')}{arrow}{choice('Handed out')}
      <div className="badge-status-cancelled">{choice('Cancelled')}</div>
    </div>
    <div className="badge-form-actions"><button type="button" onClick={onClose} disabled={busy}>{t('close')}</button>
      <button type="button" onClick={() => void save()} disabled={busy || !csrfToken || (!pending && (!selected || stale || !available))}>
        {pending ? t('badgeRetryStatus') : t('badgeSaveStatus')}
      </button></div>
  </section>
}
