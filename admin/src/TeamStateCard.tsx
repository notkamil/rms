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
  return <div className="history-list">{entries.map((entry) =>
    <details key={entry.id}>
      <summary>{t(sourceLabels[entry.source])} · {displayTime(entry.occurred_at_ms, offset)} · {entry.actor_name} · {entry.operation_kind ?? entry.kind}
        {entry.outcome && ` · ${entry.outcome}`}</summary>
      <p>{t(timeLabels[entry.time_source])} · {t('teamReceivedAt', { time: displayTime(entry.received_at_ms, offset) })}</p>
      {entry.reason && <p>{entry.reason}</p>}
      <p>{t('auditEventId', { id: entry.id })}</p>
      {entry.before_state != null && <><h4>{t('before')}</h4><pre>{JSON.stringify(entry.before_state, null, 2)}</pre></>}
      {entry.after_state != null && <><h4>{t('after')}</h4><pre>{JSON.stringify(entry.after_state, null, 2)}</pre></>}
    </details>)}</div>
}

export function TeamStateCard({ contestId, teamId, displayOffsetMinutes, refreshKey, onUpdatedAt }: {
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

  if (failed) return <p className="error" role="alert">{t('historyLoadFailed')}</p>
  if (!state) return <p>{t('teamsLoading')}</p>
  const admission = state.latest_admission
  const disqualification = state.active_disqualification
  const actions = state.history.filter((entry) => entry.source !== 'service')
  const service = state.history.filter((entry) => entry.source === 'service')
  return <>
    <div className="team-registration-facts">
      <p><span>{t('teamRegistrationState')}</span><strong>{t(state.registration_id ? 'teamsRegistered' : 'teamsNotRegistered')}</strong></p>
      <p><span>{t('teamHallAdmission')}</span><strong>{admission
        ? `${t('teamAdmitted')} · ${admission.actor_name} · ${displayTime(admission.occurred_at_ms, displayOffsetMinutes)}`
        : t(state.hall_admission_enabled ? 'teamNotAdmitted' : 'teamHallDisabled')}</strong></p>
      <p><span>{t('teamDisqualification')}</span><strong>{disqualification
        ? `${t('teamDisqualified')} · ${disqualification.reason}` : t('teamNoDisqualification')}</strong></p>
    </div>
    <section className="contest-history" aria-label={t('historyTitle')}>
      <h2>{t('teamsOperationsHistory')}</h2>
      {state.history.length === 0 && <p>{t('noAuditEvents')}</p>}
      <Entries entries={actions} offset={displayOffsetMinutes} />
      {service.length > 0 && <><h3>{t('teamServiceHistory')}</h3>
        <Entries entries={service} offset={displayOffsetMinutes} /></>}
    </section>
  </>
}
