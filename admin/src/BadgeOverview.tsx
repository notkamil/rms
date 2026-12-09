import { useCallback, useEffect, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import { t } from './i18n'

export type BadgeOverviewData = {
  sheet: { id: string; spreadsheet_id: string; sheet_gid: number } | null
  total_requests: number
  pending_requests: number
  awaiting_pickup_requests: number
  blocked_deliveries: number
  pending_deliveries: number
  sending_deliveries: number
  last_successful_delivery_ms: number | null
}

export function BadgeOverview({ displayOffsetMinutes }: { displayOffsetMinutes: number }) {
  const [data, setData] = useState<BadgeOverviewData | null>(null)
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const busy = useRef(false)
  const refresh = useCallback(async () => {
    if (busy.current) return
    busy.current = true
    setLoading(true)
    try {
      const response = await fetch('/api/admin/badges/overview', { cache: 'no-store' })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setData(await response.json() as BadgeOverviewData)
      setUpdatedAt(Date.now())
      setError('')
    } catch { setError(t('badgeOverviewLoadFailed')) }
    finally { busy.current = false; setLoading(false) }
  }, [])
  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') void refresh() }, 15_000)
    const onVisible = () => { if (document.visibilityState === 'visible') void refresh() }
    document.addEventListener('visibilitychange', onVisible)
    return () => { window.clearInterval(timer); document.removeEventListener('visibilitychange', onVisible) }
  }, [refresh])

  const sheet = data?.sheet
  const url = sheet && /^[A-Za-z0-9_-]+$/.test(sheet.spreadsheet_id) && Number.isSafeInteger(sheet.sheet_gid) && sheet.sheet_gid >= 0
    ? `https://docs.google.com/spreadsheets/d/${sheet.spreadsheet_id}/edit#gid=${sheet.sheet_gid}` : null
  return <section className="badge-overview">
    <div className="dashboard-toolbar">
      <p>{updatedAt === null ? t('overviewAutoUpdate') : `${t('overviewUpdated', { time: displayTime(updatedAt, displayOffsetMinutes) })} · ${t('overviewAutoUpdate')}`}</p>
      <button type="button" onClick={() => void refresh()} disabled={loading}>{t('overviewRefresh')}</button>
    </div>
    {error && <p role="alert" className="error">{error}</p>}
    {!data ? <p>{t('loadingDashboard')}</p> : <div className="overview-content badge-overview-content">
      <dl className="overview-facts">
        <div><dt>{t('badgeTotalRequests')}</dt><dd>{data.total_requests}</dd></div>
        <div><dt>{t('badgePendingRequests')}</dt><dd>{data.pending_requests}</dd></div>
        <div><dt>{t('badgeAwaitingPickup')}</dt><dd>{data.awaiting_pickup_requests}</dd></div>
      </dl>
      <dl className="overview-facts overview-health">
        <div className={data.blocked_deliveries ? 'overview-attention' : ''}><dt>{t('badgeBlockedDeliveries')}</dt><dd>{data.blocked_deliveries
          ? <a href="#/badges/operations">{data.blocked_deliveries}</a> : 0}</dd></div>
        <div><dt>{t('badgeSheetDelivery')}</dt><dd>{!sheet ? t('overviewSheetNotConnected') : data.blocked_deliveries
          ? t('overviewSheetNeedsAttention') : data.pending_deliveries || data.sending_deliveries
            ? t('overviewSheetUpdating') : data.last_successful_delivery_ms == null ? t('overviewSheetNoDelivery') : t('badgeNoPendingDelivery')}</dd></div>
        {data.last_successful_delivery_ms != null && <div><dt>{t('badgeLastSheetDelivery')}</dt><dd>{displayTime(data.last_successful_delivery_ms, displayOffsetMinutes)}</dd></div>}
      </dl>
      <dl className="overview-facts overview-configuration">
        <div><dt>{t('overviewSpreadsheet')}</dt><dd>{url ? <a href={url} target="_blank" rel="noopener noreferrer">{t('overviewOpenSpreadsheet')} ↗</a>
          : <a href="#/badges/setup/connection">{t('overviewSheetNotConnected')}</a>}</dd></div>
      </dl>
    </div>}
  </section>
}
