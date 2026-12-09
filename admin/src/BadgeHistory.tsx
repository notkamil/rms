import { useCallback, useEffect, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import type { BadgeCursor } from './badgeTypes'
import { t } from './i18n'

type HistoryItem = {
  id: string; source: string; action: string; actor_name: string; request_id: string | null
  before_state: unknown; after_state: unknown; created_at_ms: number
}
type HistoryPage = { events: HistoryItem[]; next_cursor: BadgeCursor | null }

export function BadgeHistory({ displayOffsetMinutes }: { displayOffsetMinutes: number }) {
  const [events, setEvents] = useState<HistoryItem[]>([])
  const [cursor, setCursor] = useState<BadgeCursor | null>(null)
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const generation = useRef(0)
  const load = useCallback(async (nextCursor: BadgeCursor | null = null) => {
    const requestGeneration = ++generation.current
    setLoading(true)
    try {
      const params = new URLSearchParams()
      if (nextCursor) { params.set('before_ms', String(nextCursor.before_ms)); params.set('before_id', nextCursor.before_id) }
      const response = await fetch(`/api/admin/badges/history?${params}`, { cache: 'no-store' })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const page = await response.json() as HistoryPage
      if (requestGeneration !== generation.current) return
      setEvents((current) => nextCursor ? [...current, ...page.events] : page.events)
      setCursor(page.next_cursor)
      if (!nextCursor) setUpdatedAt(Date.now())
      setError('')
    } catch { if (requestGeneration === generation.current) setError(t('badgeHistoryLoadFailed')) }
    finally { if (requestGeneration === generation.current) setLoading(false) }
  }, [])
  useEffect(() => { void load(); return () => { generation.current++ } }, [load])

  return <section className="badge-history">
    <div className="dashboard-toolbar"><p>{updatedAt === null ? '' : t('overviewUpdated', { time: displayTime(updatedAt, displayOffsetMinutes) })}</p>
      <button type="button" onClick={() => void load()} disabled={loading}>{t('overviewRefresh')}</button></div>
    {error && <p role="alert" className="error">{error}</p>}
    {events.length === 0 && !error ? <p>{loading ? t('loadingDashboard') : t('noAuditEvents')}</p> : <div className="history-list">
      {events.map((item) => <details key={item.id}>
        <summary>{displayTime(item.created_at_ms, displayOffsetMinutes)} · {item.actor_name} · {item.action.replaceAll('_', ' ')}</summary>
        <p>{t('auditSource', { source: item.source })} · {t('auditEventId', { id: item.id })}</p>
        {item.request_id && <p><a href={`#/badges/requests/${encodeURIComponent(item.request_id)}`}>{t('badgeOpenRequest')}</a></p>}
        {item.before_state != null && <><h4>{t('before')}</h4><pre>{JSON.stringify(item.before_state, null, 2)}</pre></>}
        {item.after_state != null && <><h4>{t('after')}</h4><pre>{JSON.stringify(item.after_state, null, 2)}</pre></>}
      </details>)}
    </div>}
    {cursor && <button type="button" onClick={() => void load(cursor)} disabled={loading}>{t('historyShowMore')}</button>}
  </section>
}
