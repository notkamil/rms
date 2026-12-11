import { useEffect, useState } from 'react'
import { displayTime } from './displayTime'
import { t } from './i18n'

export type HistoryEntry = {
  id: string
  sequence: number | null
  kind: string
  operation_kind: string | null
  source: 'legacy' | 'migration' | 'action' | 'exception' | 'service'
  actor_name: string
  occurred_at_ms: number
  received_at_ms: number
  time_source: 'device' | 'server' | 'migration'
  late?: boolean
  disqualification_id?: string
  warnings?: string[]
  reason: string | null
  outcome: string | null
  before_state?: unknown
  after_state?: unknown
}

export type TeamState = {
  contest_id: string
  team_id: string
  registration_id: string | null
  registration_version: number | null
  has_violation?: boolean
  hall_admission_enabled: boolean
  last_sequence: number
  latest_admission: HistoryEntry | null
  active_disqualification: HistoryEntry | null
  history: HistoryEntry[]
}

const sourceLabels = {
  legacy: 'teamLegacyAudit', migration: 'teamInitialTransfer', action: 'teamAction',
  exception: 'teamException', service: 'teamService',
} as const
const timeLabels = { server: 'teamServerTime', device: 'teamDeviceTime', migration: 'teamTransferTime' } as const

function Entries({ entries, offset }: { entries: HistoryEntry[]; offset: number }) {
  const decisions = new Map(entries.filter(entry => entry.kind === 'disqualification.applied').map(entry => [entry.id, entry]))
  return <div className="history-list">{entries.map((entry) =>
    <details key={entry.id}>
      <summary>{t(sourceLabels[entry.source])} · {displayTime(entry.occurred_at_ms, offset)} · {entry.actor_name} · {entry.operation_kind ?? entry.kind}
        {entry.outcome && ` · ${entry.outcome}`}</summary>
      <p>{t(timeLabels[entry.time_source])} · {t('teamReceivedAt', { time: displayTime(entry.received_at_ms, offset) })}</p>
      {entry.reason && <p>{entry.reason}</p>}
      {entry.late && <p>{t('teamLateAdmission')}</p>}
      {entry.warnings?.includes('unregistered') && <p>{t('teamAdmittedUnregistered')}</p>}
      {entry.warnings?.includes('repeat') && <p>{t('teamAdmittedAgain')}</p>}
      {entry.warnings?.includes('disqualified_offline') && <p>{t('teamOfflineViolation')}</p>}
      {entry.disqualification_id && <LinkedDecision id={entry.disqualification_id}
        decision={decisions.get(entry.disqualification_id)} offset={offset} />}
      <p>{t('auditEventId', { id: entry.id })}</p>
      {entry.before_state != null && <><h4>{t('before')}</h4><pre>{JSON.stringify(entry.before_state, null, 2)}</pre></>}
      {entry.after_state != null && <><h4>{t('after')}</h4><pre>{JSON.stringify(entry.after_state, null, 2)}</pre></>}
    </details>)}</div>
}

function LinkedDecision({ id, decision, offset }: { id: string; decision?: HistoryEntry; offset: number }) {
  return <blockquote>
    {decision && <>
      <p>{t('teamLinkedDisqualification', { actor: decision.actor_name, time: displayTime(decision.occurred_at_ms, offset), reason: decision.reason ?? '' })}</p>
      <p>{t('teamReceivedAt', { time: displayTime(decision.received_at_ms, offset) })}</p>
    </>}
    <p>{t('teamDisqualification')} · {t('auditEventId', { id })}</p>
  </blockquote>
}

function TeamActions({ state, csrfToken, onRefresh, stale }: {
  state: TeamState; csrfToken: string; onRefresh: () => void; stale: boolean
}) {
  const [sending, setSending] = useState(false)
  const [acceptedSequence, setAcceptedSequence] = useState(0)
  const [failed, setFailed] = useState(false)
  const [retry, setRetry] = useState<string | null>(null)

  function submit(kind: string, fields: object) {
    return send(JSON.stringify({ operation_id: crypto.randomUUID(), observed_sequence: state.last_sequence, kind, ...fields }))
  }

  async function send(body: string) {
    if (sending) return
    setSending(true)
    setFailed(false)
    try {
      const path = `/api/admin/contests/${encodeURIComponent(state.contest_id)}/teams/${encodeURIComponent(state.team_id)}/actions`
      const response = await fetch(path, {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken }, body,
      })
      if (response.status >= 500) throw new Error('Unknown result')
      const result = await response.json()
      if (response.ok && result.outcome === 'accepted' && Number.isSafeInteger(result.sequence)) {
        setAcceptedSequence(result.sequence)
      } else if (result.outcome === 'rejected') {
        setFailed(true)
      } else {
        throw new Error('Unknown result')
      }
      setRetry(null)
      onRefresh()
    } catch {
      setRetry(body)
    } finally {
      setSending(false)
    }
  }

  if (retry) return <section className="team-actions">
    <p role="alert" className="error">{t('teamActionUnknown')}</p>
    <button type="button" disabled={sending} onClick={() => void send(retry)}>{t('teamActionRetry')}</button>
  </section>

  if (stale) return null
  return <section className="team-actions">
    {failed && <p className="error" role="alert">{t('teamActionFailed')}</p>}
    <ActionControls key={state.last_sequence} state={state} busy={sending || state.last_sequence < acceptedSequence} submit={submit} />
  </section>
}

function ActionControls({ state, busy, submit }: {
  state: TeamState; busy: boolean; submit: (kind: string, fields: object) => Promise<void>
}) {
  const [reason, setReason] = useState('')
  const [cancelReason, setCancelReason] = useState('')
  const lifting = state.active_disqualification !== null
  const previous = state.latest_admission
  const unregistered = !state.registration_id
  return <>
    {state.hall_admission_enabled && !lifting &&
      <button type="button" disabled={busy} onClick={() => void submit('admission.mark', {
        confirm_unregistered: unregistered, confirm_repeat: Boolean(previous),
      })}>{t(unregistered ? 'teamAdmitAnyway' : previous ? 'teamAdmitAgain' : 'teamAdmit')}</button>
    }
    {previous && state.hall_admission_enabled && <div>
      <label>{t('teamCancelAdmissionReason')}
        <textarea value={cancelReason} onChange={(event) => setCancelReason(event.target.value)} disabled={busy} />
      </label>
      <button type="button" disabled={busy || !cancelReason.trim()} onClick={() => {
        if (window.confirm(t('teamCancelAdmissionConfirm'))) {
          void submit('admission.cancel', { confirmed: true, reason: cancelReason.trim() })
        }
      }}>{t('teamCancelAdmissions')}</button>
    </div>}
    <details>
      <summary>{t('teamAdditionalActions')}</summary>
      <label>{t(lifting ? 'teamLiftExplanation' : 'teamDisqualificationReason')}
        <textarea value={reason} onChange={(event) => setReason(event.target.value)} disabled={busy} />
      </label>
      <button type="button" disabled={busy || !reason.trim()} onClick={() => {
        if (window.confirm(t(lifting ? 'teamLiftConfirm' : 'teamDisqualifyConfirm'))) {
          void submit(lifting ? 'disqualification.lift' : 'disqualification.apply', { confirmed: true, reason: reason.trim() })
        }
      }}>{t(lifting ? 'teamLiftDisqualification' : 'teamDisqualify')}</button>
    </details>
  </>
}

export function TeamStateCard({ contestId, teamId, displayOffsetMinutes, refreshKey, onUpdatedAt, csrfToken, onRefresh }: {
  contestId: string; teamId: string; displayOffsetMinutes: number; refreshKey: number
  onUpdatedAt: (updated: number | null) => void
  csrfToken?: string; onRefresh: () => void
}) {
  const [state, setState] = useState<TeamState | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    const request = new AbortController()
    const load = async () => {
      const path = `/api/admin/contests/${encodeURIComponent(contestId)}/teams/${encodeURIComponent(teamId)}/state`
      try {
        const response = await fetch(path, { signal: request.signal })
        if (!response.ok) throw new Error(`HTTP ${response.status}`)
        const card = await response.json() as TeamState
        if (card.team_id !== teamId || card.contest_id !== contestId) throw new Error('Unexpected team')
        if (request.signal.aborted) return
        setState(card)
        setFailed(false)
        onUpdatedAt(Date.now())
      } catch {
        if (request.signal.aborted) return
        setFailed(true)
        onUpdatedAt(null)
      }
    }
    void load()
    return () => request.abort()
  }, [contestId, teamId, refreshKey, onUpdatedAt])

  const loadError = failed && <p className="error" role="alert">{t('historyLoadFailed')}</p>
  if (!state || state.team_id !== teamId || state.contest_id !== contestId) {
    return loadError || <p>{t('teamsLoading')}</p>
  }
  const admission = state.latest_admission
  const disqualification = state.active_disqualification
  const actions = state.history.filter((entry) => entry.source !== 'service')
  const service = state.history.filter((entry) => entry.source === 'service')
  return <>
    {loadError}
    {state.has_violation && admission && disqualification && <div className="team-admission-warning" role="alert" aria-label={t('teamViolationTitle')}>
      <strong>{t('teamViolationTitle')}</strong>
      <p>{t('teamViolationSummary', { actor: admission.actor_name, time: displayTime(admission.occurred_at_ms, displayOffsetMinutes),
        reason: disqualification.reason ?? '' })}</p>
    </div>}
    <div className="team-registration-facts">
      <p><span>{t('teamRegistrationState')}</span><strong>{t(state.registration_id ? 'teamsRegistered' : 'teamsNotRegistered')}</strong></p>
      <p><span>{t('teamHallAdmission')}</span><strong>{admission
        ? `${t('teamAdmitted')} · ${admission.actor_name} · ${displayTime(admission.occurred_at_ms, displayOffsetMinutes)}`
        : t(state.hall_admission_enabled ? 'teamNotAdmitted' : 'teamHallDisabled')}</strong></p>
      <p className={disqualification ? 'error' : undefined} role={disqualification ? 'alert' : undefined}><span>{t('teamDisqualification')}</span><strong>{disqualification
        ? `${t('teamDisqualified')} · ${disqualification.reason}` : t('teamNoDisqualification')}</strong></p>
    </div>
    {state.hall_admission_enabled && (!state.registration_id || admission) && <div className="team-admission-warning" role="alert">
      {!state.registration_id && <p>{t('teamUnregisteredWarning')}</p>}
      {admission && <p>{t('teamRepeatWarning', {
        actor: admission.actor_name, time: displayTime(admission.occurred_at_ms, displayOffsetMinutes),
      })}</p>}
    </div>}
    {csrfToken && <TeamActions key={`${contestId}/${teamId}`} stale={failed} state={state} csrfToken={csrfToken} onRefresh={onRefresh} />}
    <section className="contest-history" aria-label={t('historyTitle')}>
      <h2>{t('teamsOperationsHistory')}</h2>
      {state.history.length === 0 && <p>{t('noAuditEvents')}</p>}
      <Entries entries={actions} offset={displayOffsetMinutes} />
      {service.length > 0 && <><h3>{t('teamServiceHistory')}</h3>
        <Entries entries={service} offset={displayOffsetMinutes} /></>}
    </section>
  </>
}
