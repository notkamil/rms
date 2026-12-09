import { useCallback, useEffect, useRef, useState } from 'react'
import { displayTime, INITIAL_DISPLAY_OFFSET_MINUTES } from './displayTime'
import { t } from './i18n'

type AuditItem = {
  id: string; source: string; action: string; actor_name: string; team_number: string | null
  before_state: unknown; after_state: unknown; created_at_ms: number
  details_state?: unknown
}
type AuditCursor = { before_ms: number; before_id: string }
type AuditPage = { events: AuditItem[]; next_cursor: AuditCursor | null }

const json = (value: unknown) => JSON.stringify(value, null, 2)

export function History({ contestId, teamId, displayOffsetMinutes = INITIAL_DISPLAY_OFFSET_MINUTES, refreshKey = 0, hideToolbar = false, onUpdatedAt }: {
  contestId: string; teamId?: string; displayOffsetMinutes?: number; refreshKey?: number; hideToolbar?: boolean
  onUpdatedAt?: (value: number | null) => void
}) {
  const [events, setEvents] = useState<AuditItem[]>([])
  const [cursor, setCursor] = useState<AuditCursor | null>(null)
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const generation = useRef(0)
  const previousScope = useRef('')

  const load = useCallback(async (nextCursor: AuditCursor | null, requestGeneration: number) => {
    setLoading(true)
    setError('')
    const params = new URLSearchParams({ contest_id: contestId })
    if (teamId) params.set('team_id', teamId)
    if (nextCursor) {
      params.set('before_ms', String(nextCursor.before_ms))
      params.set('before_id', nextCursor.before_id)
    }
    try {
      const response = await fetch(`/api/admin/audit?${params}`)
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const page = await response.json() as AuditPage
      if (requestGeneration !== generation.current) return
      setEvents((current) => nextCursor ? [...current, ...page.events] : page.events)
      setCursor(page.next_cursor)
      if (!nextCursor) {
        const now = Date.now()
        setUpdatedAt(now)
        onUpdatedAt?.(now)
      }
    } catch {
      if (requestGeneration === generation.current) {
        setError(t('historyLoadFailed'))
        onUpdatedAt?.(null)
      }
    } finally {
      if (requestGeneration === generation.current) setLoading(false)
    }
  }, [contestId, teamId, onUpdatedAt])

  useEffect(() => {
    const requestGeneration = ++generation.current
    const scope = `${contestId}\u0000${teamId ?? ''}`
    if (previousScope.current !== scope) {
      setEvents([])
      setCursor(null)
      setUpdatedAt(null)
      previousScope.current = scope
    }
    void load(null, requestGeneration)
    return () => { generation.current++ }
  }, [load, refreshKey])

  const refresh = () => void load(null, ++generation.current)
  const showMore = () => { if (cursor) void load(cursor, generation.current) }
  const time = (value: number) => displayTime(value, displayOffsetMinutes)

  return <section className="contest-history" aria-label={t('historyTitle')}>
    {!hideToolbar && <div className="dashboard-toolbar">
      <p>{updatedAt === null ? '' : t('overviewUpdated', { time: time(updatedAt) })}</p>
      <button type="button" onClick={refresh} disabled={loading}>{t('overviewRefresh')}</button>
    </div>}
    {error && <p role="alert" className="error">{error}</p>}
    {updatedAt === null && loading ? <p>{t('loadingDashboard')}</p> : events.length === 0 && !error ? <p>{t('noAuditEvents')}</p> : null}
    <div className="history-list">{events.map((item) => <details key={item.id}>
      <summary>{time(item.created_at_ms)} · {item.actor_name} · {item.source === 'badge_request'
        ? t('badgeRequestAuditAction', { action: item.action.replaceAll('_', ' ') })
        : item.action} {item.team_number ? `· ${item.team_number}` : ''}</summary>
      <p>{t('auditSource', { source: item.source })} · {t('auditEventId', { id: item.id })}</p>
      {item.before_state != null && <><h4>{t('before')}</h4><pre>{json(item.before_state)}</pre></>}
      {item.after_state != null && <><h4>{t('after')}</h4><pre>{json(item.after_state)}</pre></>}
      {item.details_state != null && <><h4>{t('historyDetails')}</h4><pre>{json(item.details_state)}</pre></>}
    </details>)}</div>
    {cursor && <button type="button" onClick={showMore} disabled={loading}>{t('historyShowMore')}</button>}
  </section>
}
