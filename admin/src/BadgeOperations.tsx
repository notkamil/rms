import { useCallback, useEffect, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import { t } from './i18n'
import type { BadgeOverviewData } from './BadgeOverview'

type QueueItem = {
  id: string; request_id: string; category: string; state: string; desired_status: string
  desired_version: number; delivered_version: number; attempts: number; error_summary: string | null; created_at_ms: number
}

export function BadgeOperations({ displayOffsetMinutes }: { displayOffsetMinutes: number }) {
  const [summary, setSummary] = useState<BadgeOverviewData | null>(null)
  const [queue, setQueue] = useState<QueueItem[]>([])
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const busy = useRef(false)
  const refresh = useCallback(async () => {
    if (busy.current) return
    busy.current = true; setLoading(true)
    try {
      const [overviewResponse, dashboardResponse] = await Promise.all([
        fetch('/api/admin/badges/overview', { cache: 'no-store' }),
        fetch('/api/admin/dashboard', { cache: 'no-store' }),
      ])
      if (!overviewResponse.ok || !dashboardResponse.ok) throw new Error('Badges operations unavailable')
      const overview = await overviewResponse.json() as BadgeOverviewData
      const dashboard = await dashboardResponse.json() as { badge_queue: QueueItem[] }
      setSummary(overview); setQueue(dashboard.badge_queue.filter((item) => item.state === 'blocked'))
      setUpdatedAt(Date.now()); setError('')
    } catch { setError(t('badgeOperationsLoadFailed')) }
    finally { busy.current = false; setLoading(false) }
  }, [])
  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') void refresh() }, 15_000)
    const onVisible = () => { if (document.visibilityState === 'visible') void refresh() }
    document.addEventListener('visibilitychange', onVisible)
    return () => { window.clearInterval(timer); document.removeEventListener('visibilitychange', onVisible) }
  }, [refresh])

  return <section className="badge-operations">
    <div className="dashboard-toolbar"><p>{updatedAt === null ? t('overviewAutoUpdate')
      : `${t('overviewUpdated', { time: displayTime(updatedAt, displayOffsetMinutes) })} · ${t('overviewAutoUpdate')}`}</p>
      <button type="button" onClick={() => void refresh()} disabled={loading}>{t('overviewRefresh')}</button></div>
    {error && <p role="alert" className="error">{error}</p>}
    {!summary ? <p>{t('loadingDashboard')}</p> : <>
      <div className="operations-summary" aria-label={t('operationsSummary')}>
        <div><span>{t('badgePendingDeliveries')}</span><strong>{summary.pending_deliveries}</strong></div>
        <div><span>{t('badgeSendingDeliveries')}</span><strong>{summary.sending_deliveries}</strong></div>
        <div className={summary.blocked_deliveries ? 'operations-summary-alert' : ''}><span>{t('badgeBlockedDeliveries')}</span><strong>{summary.blocked_deliveries}</strong></div>
      </div>
      <h2>{t('badgeBlockedDeliveries')}</h2>
      {queue.length === 0 ? <p>{t('badgeNoBlockedDeliveries')}</p> : <div className="badge-blocked-list">{queue.map((item) =>
        <a key={item.id} className="badge-blocked-row" href={`#/badges/requests/${encodeURIComponent(item.request_id)}`}>
          <strong>{item.category} · {item.request_id}</strong>
          <span>{item.error_summary ?? t('badgeDeliveryNeedsReview')}</span>
          <small>{t('badgeTargetStatus')}: {item.desired_status} · {t('badgeAttempts')}: {item.attempts} · {displayTime(item.created_at_ms, displayOffsetMinutes)}</small>
        </a>)}</div>}
    </>}
  </section>
}
