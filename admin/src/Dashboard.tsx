import { useCallback, useEffect, useState } from 'react'
import { t } from './i18n'
import { teamUrl, type TeamFilters } from './teamFilters'
import { displayTime, INITIAL_DISPLAY_OFFSET_MINUTES } from './displayTime'
import { RegistrationConflicts } from './RegistrationConflicts'
import { CheckinDiscrepancies } from './CheckinDiscrepancies'

type ContestStats = {
  id: string; name: string; total_teams: number; registered_teams: number; registered_with_comment: number
  unregistered_teams: number; admitted_teams: number; registered_not_admitted: number
  admitted_not_registered: number; disqualified_teams: number; teams_with_violation: number
  pending: number; inflight: number; blocked: number; undelivered: number; unresolved_conflicts: number
  last_successful_delivery_ms: number | null; checkin_bound: boolean; badges_bound: boolean
  checkin_spreadsheet_id: string | null; checkin_sheet_gid: number | null
  all_backend_changes_delivered: boolean
}
type QueueItem = {
  id: string; contest_id: string; contest_name: string; team_id: string; team_number: string
  state: string; desired_version: number; delivered_version: number; attempts: number
  error_summary: string | null; created_at_ms: number
}
type BadgeQueueItem = {
  id: string; request_id: string; category: string; state: string; desired_status: string
  desired_version: number; delivered_version: number; attempts: number
  error_summary: string | null; created_at_ms: number
}
type ConflictItem = {
  id: string; contest_id: string; team_number: string; kind: string
  previous_projection: unknown; observed_projection: unknown; desired_projection: unknown; created_at_ms: number
}
type AuditItem = {
  id: string; source: string; action: string; actor_id: string | null; actor_name: string
  contest_id: string | null; team_number: string | null; before_state: unknown; after_state: unknown; created_at_ms: number
}
type RegistrarItem = {
  id: string; display_name: string; revoked: boolean; contest_grants: number; badge_role: string | null; last_seen_at_ms: number
}
type DashboardData = {
  contests: ContestStats[]; queue: QueueItem[]; badge_queue?: BadgeQueueItem[]; unresolved_conflicts: ConflictItem[]; audit: AuditItem[]
  registrars: RegistrarItem[]
  integration: {
    checkin_credentials_configured: boolean; checkin_last_successful_delivery_ms: number | null; badges_delivery_available: boolean
    badges_last_successful_delivery_ms?: number | null
    badges_pending?: number; badges_inflight?: number; badges_blocked?: number; badges_undelivered?: number
    oldest_outbox_age_seconds?: number | null
    intake_queued?: number; intake_oldest_queued_age_seconds?: number | null
    sheets_pacing?: { read_requests: number; write_requests: number; last_successful_request_at_ms: number | null; last_429_at_ms: number | null; retry_after_ms: number | null } | null
  }
}

const json = (value: unknown) => JSON.stringify(value, null, 2)

export function Dashboard({ csrfToken, displayOffsetMinutes = INITIAL_DISPLAY_OFFSET_MINUTES, view = 'all', contestId, materials = [] }: {
  csrfToken: string; displayOffsetMinutes?: number; view?: 'all' | 'global' | 'overview' | 'operations' | 'badges'; contestId?: string; materials?: string[]
}) {
  const time = (value: number | null) => value == null ? t('never') : displayTime(value, displayOffsetMinutes)
  const [data, setData] = useState<DashboardData | null>(null)
  const [lastUpdatedAt, setLastUpdatedAt] = useState<number | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(false)
  const [operationsRefreshKey, setOperationsRefreshKey] = useState(0)
  const [sheetDiscrepancyCount, setSheetDiscrepancyCount] = useState<number | null>(null)
  const [registrationConflictCount, setRegistrationConflictCount] = useState<number | null>(null)
  const [sheetUpdatedAt, setSheetUpdatedAt] = useState<number | null>(null)
  const [registrationUpdatedAt, setRegistrationUpdatedAt] = useState<number | null>(null)

  const reportSheetCount = useCallback((count: number | null) => {
    setSheetDiscrepancyCount(count)
    setSheetUpdatedAt(count === null ? null : Date.now())
  }, [])
  const reportRegistrationCount = useCallback((count: number | null) => {
    setRegistrationConflictCount(count)
    setRegistrationUpdatedAt(count === null ? null : Date.now())
  }, [])

  const refresh = useCallback(async () => {
    setLoading(true)
    try {
      const path = contestId ? `/api/admin/dashboard?contest_id=${encodeURIComponent(contestId)}`
        : view === 'global' ? '/api/admin/dashboard?global_only=true' : '/api/admin/dashboard'
      const response = await fetch(path)
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setData(await response.json() as DashboardData)
      setLastUpdatedAt(Date.now())
      setError('')
    } catch { setError(t('dashboardLoadFailed')) }
    finally { setLoading(false) }
  }, [contestId, view])

  const refreshOperations = useCallback(() => {
    void refresh()
    setOperationsRefreshKey((key) => key + 1)
  }, [refresh])

  useEffect(() => {
    void refresh()
    const interval = window.setInterval(() => {
      if (document.visibilityState === 'visible') {
        if (view === 'operations') refreshOperations()
        else void refresh()
      }
    }, 15_000)
    const onVisible = () => {
      if (document.visibilityState === 'visible') {
        if (view === 'operations') refreshOperations()
        else if (view === 'overview') void refresh()
      }
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => { window.clearInterval(interval); document.removeEventListener('visibilitychange', onVisible) }
  }, [refresh, refreshOperations, view])

  useEffect(() => {
    setLastUpdatedAt(null)
    setSheetDiscrepancyCount(null)
    setRegistrationConflictCount(null)
    setSheetUpdatedAt(null)
    setRegistrationUpdatedAt(null)
  }, [contestId])

  const contests = view === 'all' || view === 'global' ? data?.contests ?? [] : data?.contests.filter((contest) => contest.id === contestId) ?? []
  const queue = view === 'all' ? data?.queue ?? [] : data?.queue.filter((item) => item.contest_id === contestId) ?? []
  const visibleQueue = view === 'operations' ? queue.filter((item) => item.state === 'blocked') : queue
  const audit = view === 'global' ? data?.audit.filter((item) => item.contest_id == null) ?? [] : data?.audit ?? []
  const title = view === 'overview' ? t('overviewTitle') : view === 'operations' ? t('operationsTitle')
    : view === 'global' ? t('systemOverviewTitle')
      : view === 'badges' ? t('badgeDeliveryTitle') : t('dashboardTitle')
  const operationsUpdatedAt = lastUpdatedAt !== null && sheetUpdatedAt !== null && registrationUpdatedAt !== null
    ? Math.min(lastUpdatedAt, sheetUpdatedAt, registrationUpdatedAt) : null
  const displayedUpdatedAt = view === 'operations' ? operationsUpdatedAt : lastUpdatedAt

  return <section className={view === 'overview' ? 'contest-overview' : view === 'operations' ? 'contest-operations' : 'contest-setup'} aria-label={title}>
    {(view === 'overview' || view === 'operations') && <div className="dashboard-toolbar">
      <p>{displayedUpdatedAt !== null
        ? `${t('overviewUpdated', { time: time(displayedUpdatedAt) })} · ${t('overviewAutoUpdate')}`
        : t('overviewAutoUpdate')}</p>
      <button type="button" onClick={view === 'operations' ? refreshOperations : () => void refresh()} disabled={loading}>{t('overviewRefresh')}</button>
    </div>}
    {view !== 'overview' && view !== 'operations' && <h2>{title} <button type="button" onClick={() => void refresh()} disabled={loading}>{t('refreshDashboard')}</button></h2>}
    {error && <p role="alert" className="error">{view === 'overview' && data ? t('overviewRefreshFailed') : error}</p>}
    {!data ? <p>{loading ? t('loadingDashboard') : view === 'overview' ? t('overviewNoData') : t('loadingDashboard')}</p> : <>
      {view === 'overview' && contests.map((contest) => {
        const sheetStatus = !contest.checkin_bound ? t('overviewSheetNotConnected')
          : contest.blocked > 0 || contest.unresolved_conflicts > 0 ? t('overviewSheetNeedsAttention')
            : contest.undelivered > 0 ? t('overviewSheetUpdating')
              : contest.last_successful_delivery_ms == null ? t('overviewSheetNoDelivery') : t('overviewSheetUpToDate')
        const spreadsheetUrl = contest.checkin_spreadsheet_id && /^[A-Za-z0-9_-]+$/.test(contest.checkin_spreadsheet_id)
          && Number.isSafeInteger(contest.checkin_sheet_gid) && (contest.checkin_sheet_gid ?? -1) >= 0
          ? `https://docs.google.com/spreadsheets/d/${contest.checkin_spreadsheet_id}/edit#gid=${contest.checkin_sheet_gid}` : null
        const countLink = (label: string, count: number, filters: TeamFilters) =>
          <div className={filters.violation ? 'overview-violation' : undefined}><dt>{label}</dt><dd><a href={teamUrl(contest.id, filters)} aria-label={`${label} ${count}`}>{count}</a></dd></div>
        return <div key={contest.id} className="overview-content">
          <dl className="overview-facts">
            {contest.teams_with_violation > 0 && countLink(t('overviewViolations'), contest.teams_with_violation, { violation: true })}
            {countLink(t('overviewTotalTeams'), contest.total_teams, {})}
            {countLink(t('overviewRegisteredTotal'), contest.registered_teams, { registered: true })}
            {countLink(t('teamsNotRegistered'), contest.unregistered_teams, { registered: false })}
            {countLink(t('teamAdmitted'), contest.admitted_teams, { admitted: true })}
            {countLink(t('overviewRegisteredNotAdmitted'), contest.registered_not_admitted, { registered: true, admitted: false })}
            {countLink(t('overviewAdmittedNotRegistered'), contest.admitted_not_registered, { registered: false, admitted: true })}
            {contest.disqualified_teams > 0 && countLink(t('overviewDisqualified'), contest.disqualified_teams, { disqualified: true })}
            <div><dt>{t('overviewRegisteredPlain')}</dt><dd>{contest.registered_teams - contest.registered_with_comment}</dd></div>
            <div><dt>{t('overviewRegisteredWithComment')}</dt><dd>{contest.registered_with_comment}</dd></div>
          </dl>
          <dl className="overview-facts overview-health">
            <div><dt>{t('overviewUnresolvedConflicts')}</dt><dd>{contest.unresolved_conflicts > 0
              ? <a href={`#/contests/${encodeURIComponent(contest.id)}/operations`}>{contest.unresolved_conflicts}</a>
              : contest.unresolved_conflicts}</dd></div>
            {contest.blocked > 0 && <div className="overview-attention"><dt>{t('overviewBlockedDeliveries')}</dt><dd><a href={`#/contests/${encodeURIComponent(contest.id)}/operations`}>{contest.blocked}</a></dd></div>}
            <div><dt>{t('overviewCheckinSheet')}</dt><dd className={contest.blocked > 0 || contest.unresolved_conflicts > 0 ? 'overview-attention' : ''}>{sheetStatus}</dd></div>
            {contest.last_successful_delivery_ms != null && <div><dt>{t('overviewLastSheetSync')}</dt><dd>{time(contest.last_successful_delivery_ms)}</dd></div>}
          </dl>
          <dl className="overview-facts overview-configuration">
            <div><dt>{t('overviewSpreadsheet')}</dt><dd>{spreadsheetUrl
              ? <a href={spreadsheetUrl} target="_blank" rel="noopener noreferrer">{t('overviewOpenSpreadsheet')} ↗</a>
              : t('overviewSheetNotConnected')}</dd></div>
            <div><dt>{t('materials')}</dt><dd>{materials.length ? materials.join(', ') : t('overviewNoMaterials')}</dd></div>
            <div><dt>{t('overviewBadges')}</dt><dd>{contest.badges_bound ? t('linkActive') : t('linkInactive')}</dd></div>
          </dl>
        </div>
      })}
      {(view === 'all' || view === 'global') && <div className="dashboard-grid">{contests.map((contest) => <article className="preview" key={contest.id}>
        <h3>{contest.name}</h3>
        <p>{t('teamRegistrationCount', { registered: contest.registered_teams, total: contest.total_teams })} · {t('withCommentCount', { count: contest.registered_with_comment })}</p>
        <p>{t('outboxCounts', { pending: contest.pending, inflight: contest.inflight, blocked: contest.blocked })}</p>
        <p>{t('unresolvedCount', { count: contest.unresolved_conflicts })}</p>
        <p>{t('lastSuccessfulDelivery', { time: time(contest.last_successful_delivery_ms) })}</p>
        <strong className={contest.all_backend_changes_delivered ? '' : 'error'}>
          {contest.all_backend_changes_delivered ? t('allDelivered') : t('outstandingChanges', { count: contest.undelivered })}
        </strong>
      </article>)}</div>}
      {(view === 'all' || view === 'global') && <><h3>{t('externalConnections')}</h3>
      <p>{data.integration.checkin_credentials_configured ? t('checkinCredentialsConfigured') : t('checkinCredentialsMissing')}</p>
      <p>{t('lastSuccessfulDelivery', { time: time(data.integration.checkin_last_successful_delivery_ms) })}</p>
      <p>{t('sheetsLastContact', { time: time(data.integration.sheets_pacing?.last_successful_request_at_ms ?? null) })}</p>
      {data.integration.oldest_outbox_age_seconds != null && <p>{t('sheetsOldestPending', { age: Math.max(0, Math.floor(data.integration.oldest_outbox_age_seconds / 60)) })}</p>}
      {data.integration.sheets_pacing?.last_429_at_ms != null && <p className="error">{t('sheetsLastThrottled', {
        time: time(data.integration.sheets_pacing.last_429_at_ms),
        retry: data.integration.sheets_pacing.retry_after_ms == null ? t('unknown') : `${Math.ceil(data.integration.sheets_pacing.retry_after_ms / 1000)} s`,
      })}</p>}
      </>}
      {(view === 'all' || view === 'global' || view === 'badges') && <>
      <p>{data.integration.badges_delivery_available ? t('badgesDeliveryAvailable') : t('badgesDeliveryUnavailable')}</p>
      {data.integration.badges_last_successful_delivery_ms !== undefined && <p>{t('lastBadgeDelivery', { time: time(data.integration.badges_last_successful_delivery_ms) })}</p>}
      {data.integration.badges_undelivered !== undefined && <p>{t('badgeOutboxCounts', { pending: data.integration.badges_pending ?? 0, inflight: data.integration.badges_inflight ?? 0,
        blocked: data.integration.badges_blocked ?? 0, undelivered: data.integration.badges_undelivered })}</p>}
      </>}
      {(view === 'all' || view === 'global') && <>
      {data.integration.intake_queued !== undefined && <p>{t('intakeQueued', { count: data.integration.intake_queued,
        age: data.integration.intake_oldest_queued_age_seconds == null ? t('never') : `${Math.max(0, Math.floor(data.integration.intake_oldest_queued_age_seconds / 60))} min` })}</p>}
      </>}
      {view === 'operations' && <>
        <div className="operations-summary" aria-label={t('operationsSummary')}>
          <div className={contests[0]?.blocked ? 'operations-summary-alert' : ''}>
            <span>{t('overviewBlockedDeliveries')}</span><strong>{contests[0]?.blocked ?? 0}</strong>
          </div>
          <div className={sheetDiscrepancyCount ? 'operations-summary-alert' : ''}>
            <span>{t('unresolvedConflicts')}</span><strong>{sheetDiscrepancyCount ?? '…'}</strong>
          </div>
          <div className={registrationConflictCount ? 'operations-summary-alert' : ''}>
            <span>{t('registrationConflictsTitle')}</span><strong>{registrationConflictCount ?? '…'}</strong>
          </div>
        </div>
      </>}
      {(view === 'all' || view === 'operations') && <div className={view === 'operations' ? 'operations-list' : undefined}><h3>{t('sheetsQueue')}</h3>
      {view === 'operations' && ((contests[0]?.pending ?? 0) > 0 || (contests[0]?.inflight ?? 0) > 0) &&
        <p className="operations-delivery-progress">{t('operationsDeliveryProgress', { pending: contests[0]?.pending ?? 0, sending: contests[0]?.inflight ?? 0 })}</p>}
      {visibleQueue.length === 0 ? <p>{t(view === 'operations' ? 'blockedQueueEmpty' : 'queueEmpty')}</p> : <div className="table-scroll"><table><thead><tr>
        {view === 'all' && <th>{t('contest')}</th>}<th>{t('teamNumber')}</th><th>{t('deliveryState')}</th><th>{t('versions')}</th><th>{t('attempts')}</th><th>{t('createdAt')}</th><th>{t('errorSummary')}</th>
      </tr></thead><tbody>{visibleQueue.map((item) => <tr key={item.id}>
        {view === 'all' && <td>{item.contest_name}</td>}<td>{item.team_number}</td><td>{item.state}</td>
        <td>{item.delivered_version} / {item.desired_version}</td><td>{item.attempts}</td><td>{time(item.created_at_ms)}</td><td>{item.error_summary ?? '—'}</td>
      </tr>)}</tbody></table></div>}</div>}
      {(view === 'all' || view === 'badges') && data.badge_queue && <><h3>{t('badgeSheetsQueue')}</h3>
      {data.badge_queue.length === 0 ? <p>{t('badgeQueueEmpty')}</p> : <div className="table-scroll"><table><thead><tr>
        <th>{t('requestId')}</th><th>{t('badgeCategory')}</th><th>{t('deliveryState')}</th><th>{t('badgeDesiredStatus')}</th><th>{t('versions')}</th><th>{t('attempts')}</th><th>{t('createdAt')}</th><th>{t('errorSummary')}</th>
      </tr></thead><tbody>{data.badge_queue.map((item) => <tr key={item.id}>
        <td>{item.request_id}</td><td>{item.category}</td><td>{item.state}</td><td>{item.desired_status}</td>
        <td>{item.delivered_version} / {item.desired_version}</td><td>{item.attempts}</td><td>{time(item.created_at_ms)}</td><td>{item.error_summary ?? '—'}</td>
      </tr>)}</tbody></table></div>}</>}
      {(view === 'all' || view === 'operations') && <>
        <CheckinDiscrepancies csrfToken={csrfToken} contestId={contestId} displayOffsetMinutes={displayOffsetMinutes}
          autoLoad={view === 'operations'} refreshKey={operationsRefreshKey} onCountChange={reportSheetCount}
          onResolved={() => void refresh()} />
        <RegistrationConflicts csrfToken={csrfToken} contestId={contestId} displayOffsetMinutes={displayOffsetMinutes}
          autoLoad={view === 'operations'} refreshKey={operationsRefreshKey} onCountChange={reportRegistrationCount}
          onResolved={() => void refresh()} />
      </>}
      {(view === 'all' || view === 'global') && <><h3>{t('auditTitle')}</h3>
      {audit.length === 0 ? <p>{t('noAuditEvents')}</p> : audit.map((item) => <details key={item.id}>
        <summary>{time(item.created_at_ms)} · {item.actor_name} · {item.action} {item.team_number ? `· ${item.team_number}` : ''}</summary>
        <p>{t('auditSource', { source: item.source })} · {t('auditEventId', { id: item.id })}</p>
        {item.before_state != null && <><h4>{t('before')}</h4><pre>{json(item.before_state)}</pre></>}
        {item.after_state != null && <><h4>{t('after')}</h4><pre>{json(item.after_state)}</pre></>}
      </details>)}</>}
      {(view === 'all' || view === 'global') && <><h3>{t('registrarsTitle')}</h3>
      {data.registrars.length === 0 ? <p>{t('noRegistrars')}</p> : <div className="table-scroll"><table><thead><tr>
        <th>{t('displayName')}</th><th>{t('contestGrants')}</th><th>{t('badgeAccessRole')}</th><th>{t('lastSeen')}</th><th>{t('accessState')}</th>
      </tr></thead><tbody>{data.registrars.map((item) => <tr key={item.id}>
        <td>{item.display_name}</td><td>{item.contest_grants}</td><td>{item.badge_role ?? '—'}</td><td>{time(item.last_seen_at_ms)}</td>
        <td>{item.revoked ? t('revoked') : t('active')}</td>
      </tr>)}</tbody></table></div>}</>}
    </>}
  </section>
}
