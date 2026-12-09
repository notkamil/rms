import { useCallback, useEffect, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import { BadgeRequestCard } from './BadgeRequestCard'
import { BadgeRequestForm } from './BadgeRequestForm'
import { BadgeStatusEditor } from './BadgeStatusEditor'
import { BADGE_STATUSES, type BadgeCursor, type BadgeRequest } from './badgeTypes'
import { t } from './i18n'

type RequestPage = { requests: BadgeRequest[]; next_cursor: BadgeCursor | null }
type RequestEvent = { id: string; action: string; status: string | null; actor: string | null; created_at: string }
type RequestDetail = BadgeRequest & { history: RequestEvent[] }

function value(value: string | null | undefined) { return value?.trim() || t('badgeNotSet') }

export function BadgeRequests({ selectedId, newRequest = false, csrfToken, displayOffsetMinutes, onDraftCleared }: {
  selectedId?: string; newRequest?: boolean; csrfToken: string; displayOffsetMinutes: number; onDraftCleared: () => void
}) {
  const [requests, setRequests] = useState<BadgeRequest[]>([])
  const [cursor, setCursor] = useState<BadgeCursor | null>(null)
  const [detail, setDetail] = useState<RequestDetail | null>(null)
  const [search, setSearch] = useState('')
  const [status, setStatus] = useState('')
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [detailUpdatedAt, setDetailUpdatedAt] = useState<number | null>(null)
  const [loading, setLoading] = useState(false)
  const [detailLoading, setDetailLoading] = useState(false)
  const [error, setError] = useState('')
  const [detailError, setDetailError] = useState('')
  const [statusOpen, setStatusOpen] = useState(false)
  const listGeneration = useRef(0)
  const detailGeneration = useRef(0)

  const loadList = useCallback(async (nextCursor: BadgeCursor | null = null, replace = false) => {
    const requestGeneration = ++listGeneration.current
    setLoading(true)
    try {
      const params = new URLSearchParams()
      if (search.trim()) params.set('search', search.trim())
      if (status) params.set('status', status)
      if (nextCursor) { params.set('before_ms', String(nextCursor.before_ms)); params.set('before_id', nextCursor.before_id) }
      const response = await fetch(`/api/admin/badges/requests?${params}`, { cache: 'no-store' })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const page = await response.json() as RequestPage
      if (requestGeneration !== listGeneration.current) return
      setRequests((current) => {
        if (replace) return page.requests
        const freshIds = new Set(page.requests.map((item) => item.id))
        const existingIds = new Set(current.map((item) => item.id))
        return nextCursor
          ? [...current, ...page.requests.filter((item) => !existingIds.has(item.id))]
          : [...page.requests, ...current.filter((item) => !freshIds.has(item.id))]
      })
      setCursor((previous) => nextCursor || replace ? page.next_cursor : previous ?? page.next_cursor)
      if (!nextCursor) setUpdatedAt(Date.now())
      setError('')
    } catch { if (requestGeneration === listGeneration.current) setError(t('badgeRequestsLoadFailed')) }
    finally { if (requestGeneration === listGeneration.current) setLoading(false) }
  }, [search, status])

  useEffect(() => {
    listGeneration.current++
    setRequests([]); setCursor(null); setUpdatedAt(null)
    const timer = window.setTimeout(() => { void loadList(null, true) }, search ? 250 : 0)
    return () => { window.clearTimeout(timer); listGeneration.current++ }
  }, [search, status, loadList])

  useEffect(() => {
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') void loadList() }, 15_000)
    const onVisible = () => { if (document.visibilityState === 'visible') void loadList() }
    document.addEventListener('visibilitychange', onVisible)
    return () => { window.clearInterval(timer); document.removeEventListener('visibilitychange', onVisible) }
  }, [loadList])

  const loadDetail = useCallback(async () => {
    if (!selectedId) return
    const generation = ++detailGeneration.current
    setDetailLoading(true)
    try {
      const response = await fetch(`/api/admin/badges/requests/${encodeURIComponent(selectedId)}`, { cache: 'no-store' })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const result = await response.json() as RequestDetail
      if (generation !== detailGeneration.current) return
      setDetail(result); setDetailUpdatedAt(Date.now()); setDetailError('')
    } catch { if (generation === detailGeneration.current) setDetailError(t('badgeDetailLoadFailed')) }
    finally { if (generation === detailGeneration.current) setDetailLoading(false) }
  }, [selectedId])
  useEffect(() => {
    setDetail(null); setDetailUpdatedAt(null); setDetailError('')
    setStatusOpen(false)
    if (selectedId) void loadDetail()
    const timer = window.setInterval(() => { if (selectedId && document.visibilityState === 'visible') void loadDetail() }, 15_000)
    return () => { window.clearInterval(timer); detailGeneration.current++ }
  }, [selectedId, loadDetail])

  const displayedUpdatedAt = selectedId ? detailUpdatedAt : updatedAt
  const toolbar = <div className="dashboard-toolbar"><p>{displayedUpdatedAt === null ? t('overviewAutoUpdate')
    : `${t('overviewUpdated', { time: displayTime(displayedUpdatedAt, displayOffsetMinutes) })} · ${t('overviewAutoUpdate')}`}</p>
    <button type="button" onClick={() => { void loadList(null, !cursor); if (selectedId) void loadDetail() }} disabled={loading || detailLoading}>{t('overviewRefresh')}</button></div>

  if (newRequest) return <BadgeRequestForm csrfToken={csrfToken} onDraftCleared={onDraftCleared} />

  if (selectedId) return <section className="badge-requests badge-request-detail">
    {toolbar}<a href="#/badges/requests">← {t('badgeRequestsTitle')}</a>
    {detailError && <p role="alert" className="error">{detailError}</p>}
    {!detail ? <p>{detailLoading ? t('loadingDashboard') : t('badgeRequestNotFound')}</p> : <>
      <BadgeRequestCard request={detail} displayOffsetMinutes={displayOffsetMinutes} />
      {detail.status !== detail.intended_status && <p>{t('badgeIntendedStatus')}: {detail.intended_status}</p>}
      {!statusOpen && <div className="badge-request-actions"><button type="button" onClick={() => setStatusOpen(true)}>{t('badgeChangeStatus')}</button></div>}
      {statusOpen && <BadgeStatusEditor request={detail} csrfToken={csrfToken} onClose={() => setStatusOpen(false)}
        onSaved={() => { setStatusOpen(false); void loadDetail() }} onRefresh={() => { void loadDetail() }} />}
      <h2>{t('badgeRequestDetails')}</h2>
      <dl className="badge-detail-facts">
        <div><dt>{t('badgeCategory')}</dt><dd>{detail.category.name}</dd></div>
        <div><dt>{t('badgeNumber')}</dt><dd>{value(detail.number)}</dd></div>
        <div><dt>{t('badgeNameField')}</dt><dd>{value(detail.name)}</dd></div>
        <div><dt>{t('badgeSurname')}</dt><dd>{value(detail.surname)}</dd></div>
        <div><dt>{t('badgeUniversity')}</dt><dd>{value(detail.univ)}</dd></div>
        <div><dt>{t('badgeTeam')}</dt><dd>{value(detail.team)}</dd></div>
        <div><dt>{t('badgeSource')}</dt><dd>{detail.source}</dd></div>
        <div><dt>{t('badgeCreatedBy')}</dt><dd>{value(detail.created_by_name)}</dd></div>
        <div><dt>{t('contest')}</dt><dd>{value(detail.contest_name)}</dd></div>
        <div><dt>{t('badgeUpdatedAt')}</dt><dd>{displayTime(Date.parse(detail.last_updated_at), displayOffsetMinutes)}</dd></div>
        <div><dt>{t('badgeUpdatedBy')}</dt><dd>{value(detail.by_whom)}</dd></div>
        <div><dt>{t('requestId')}</dt><dd className="badge-request-id">{detail.id}</dd></div>
      </dl>
      <h2>{t('badgeRequestHistory')}</h2>
      {detail.history.length === 0 ? <p>{t('noAuditEvents')}</p> : <ol className="badge-request-history">{detail.history.map((item) =>
        <li key={item.id}><strong>{item.status ?? item.action.replaceAll('_', ' ')}</strong> · {value(item.actor)}
          <small>{displayTime(Date.parse(item.created_at), displayOffsetMinutes)}</small></li>)}</ol>}
    </>}
  </section>

  return <section className="badge-requests">{toolbar}
    {error && <p role="alert" className="error">{error}</p>}
    <div className="badge-request-list-actions"><a className="action-link" href="#/badges/requests/new">{t('badgeNewRequest')}</a></div>
    <div className="badge-request-controls">
      <label>{t('badgeSearchLabel')}<input type="search" maxLength={128} value={search} onChange={(event) => setSearch(event.target.value)} placeholder={t('badgeSearchPlaceholder')} /></label>
      <label>{t('fieldStatus')}<select value={status} onChange={(event) => setStatus(event.target.value)}>
        <option value="">{t('teamsFilterAll')}</option>{BADGE_STATUSES.map((item) => <option key={item} value={item}>{item}</option>)}
      </select></label>
    </div>
    {requests.length === 0 && !error ? <p>{loading ? t('loadingDashboard') : t('badgeNoRequests')}</p> : <div className="badge-request-list">{requests.map((request) =>
      <BadgeRequestCard key={request.id} request={request} displayOffsetMinutes={displayOffsetMinutes} href={`#/badges/requests/${encodeURIComponent(request.id)}`} />)}</div>}
    {cursor && <button type="button" onClick={() => void loadList(cursor)} disabled={loading}>{t('historyShowMore')}</button>}
  </section>
}
