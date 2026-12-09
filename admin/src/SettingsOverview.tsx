import { useCallback, useEffect, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import { t } from './i18n'

type ContestHealth = {
  id: string
  name: string
  checkin_bound: boolean
  blocked: number
  unresolved_conflicts: number
}

type Snapshot = {
  contests: ContestHealth[]
  badges: { sheet: { id: string } | null; blocked_deliveries: number }
}

export function SettingsOverview({ displayOffsetMinutes }: { displayOffsetMinutes: number }) {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [backendReady, setBackendReady] = useState<boolean | null>(null)
  const [googleConfigured, setGoogleConfigured] = useState<boolean | null>(null)
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(false)
  const busy = useRef(false)

  const refresh = useCallback(async () => {
    if (busy.current) return
    busy.current = true
    setLoading(true)
    try {
      const ready = await fetch('/health/ready', { cache: 'no-store' }).then(response => response.ok).catch(() => false)
      setBackendReady(ready)
      if (!ready) throw new Error('Backend is unavailable')
      void fetch('/api/admin/google-credential', { cache: 'no-store' })
        .then(async (response) => response.ok ? response.json() as Promise<{ configured: boolean }> : null)
        .then((credential) => setGoogleConfigured(credential?.configured ?? false))
        .catch(() => setGoogleConfigured(false))
      const [dashboardResponse, badgesResponse] = await Promise.all([
        fetch('/api/admin/dashboard?global_only=true', { cache: 'no-store' }),
        fetch('/api/admin/badges/overview', { cache: 'no-store' }),
      ])
      if (!dashboardResponse.ok || !badgesResponse.ok) throw new Error('Overview is unavailable')
      const [dashboard, badges] = await Promise.all([
        dashboardResponse.json() as Promise<{ contests: ContestHealth[] }>,
        badgesResponse.json() as Promise<Snapshot['badges']>,
      ])
      setSnapshot({ contests: dashboard.contests, badges })
      setUpdatedAt(Date.now())
      setError('')
    } catch { setError(t('settingsOverviewLoadFailed')) }
    finally { busy.current = false; setLoading(false) }
  }, [])

  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') void refresh() }, 15_000)
    const onVisible = () => { if (document.visibilityState === 'visible') void refresh() }
    document.addEventListener('visibilitychange', onVisible)
    return () => { window.clearInterval(timer); document.removeEventListener('visibilitychange', onVisible) }
  }, [refresh])

  return <section className="settings-overview" aria-label={t('overviewTitle')}>
    <div className="dashboard-toolbar">
      <p>{updatedAt === null ? t('overviewAutoUpdate') : `${t('overviewUpdated', { time: displayTime(updatedAt, displayOffsetMinutes) })} · ${t('overviewAutoUpdate')}`}</p>
      <button type="button" onClick={() => void refresh()} disabled={loading}>{t('overviewRefresh')}</button>
    </div>
    {error && <p role="alert" className="error">{error}</p>}
    <div className="settings-health-row">
      <span>{t('settingsBackend')}</span>
      <strong className={backendReady === false ? 'settings-health-problem' : backendReady ? 'settings-health-ok' : ''}>{backendReady === null ? t('settingsChecking') : backendReady ? t('settingsReady') : t('settingsUnavailable')}</strong>
    </div>
    <a className="settings-health-row" href="#/settings/general">
      <span>{t('googleCredentialTitle')}</span>
      <strong className={googleConfigured ? 'settings-health-ok' : 'settings-health-missing'}>{googleConfigured === null ? t('settingsChecking') : googleConfigured ? t('settingsReady') : t('settingsNeedsSetup')}</strong>
    </a>
    {!snapshot ? <p>{t('loadingDashboard')}</p> : <>
      <h2>{t('contestsTitle')}</h2>
      {snapshot.contests.length === 0 ? <p>{t('noContestsYet')}</p> : <div className="settings-summary-list">
        {snapshot.contests.map(contest => <a key={contest.id} className="settings-summary-row" href={`#/contests/${encodeURIComponent(contest.id)}/overview`}>
          <span>{contest.name}</span>
          <span className={!contest.checkin_bound ? 'settings-health-missing' : contest.blocked > 0 || contest.unresolved_conflicts > 0 ? 'settings-health-problem' : 'settings-health-ok'}>
            {!contest.checkin_bound ? t('settingsNeedsSetup') : contest.blocked > 0 || contest.unresolved_conflicts > 0 ? t('settingsNeedsAttention') : t('settingsSheetConnected')}
          </span>
        </a>)}
      </div>}
      <h2>{t('badgesNavigation')}</h2>
      <a className="settings-summary-row" href="#/badges/overview">
        <span>{t('settingsBadgeSystem')}</span>
        <span className={!snapshot.badges.sheet ? 'settings-health-missing' : snapshot.badges.blocked_deliveries > 0 ? 'settings-health-problem' : 'settings-health-ok'}>{!snapshot.badges.sheet ? t('settingsNeedsSetup') : snapshot.badges.blocked_deliveries > 0 ? t('settingsNeedsAttention') : t('settingsSheetConnected')}</span>
      </a>
    </>}
  </section>
}
