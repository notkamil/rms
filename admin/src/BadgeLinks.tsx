import { useCallback, useEffect, useState } from 'react'
import { t } from './i18n'

type Contest = {
  id: string; name: string; checkin_gid: number | null; badge_sheet_id: string | null; replacement_badge_category: string | null
}
type Category = { name: string }

async function read<T>(response: Response): Promise<T> {
  if (!response.ok) {
    const body = await response.json().catch(() => ({})) as { error?: string }
    throw new Error(body.error ?? `HTTP ${response.status}`)
  }
  return response.json() as Promise<T>
}

export function BadgeLinks({ csrfToken, sheetId, onChanged, catalogVersion = 0 }: { csrfToken: string; sheetId: string | null; onChanged?: () => void; catalogVersion?: number }) {
  const [contests, setContests] = useState<Contest[]>([])
  const [categories, setCategories] = useState<Category[]>([])
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const [editing, setEditing] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [newContestId, setNewContestId] = useState('')
  const [busy, setBusy] = useState('')
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')

  const refresh = useCallback(async () => {
    const list = await read<Contest[]>(await fetch('/api/admin/contests'))
    const catalog = sheetId ? await read<Category[]>(await fetch(`/api/admin/badges/${sheetId}/categories`)) : []
    setContests(list)
    setCategories(catalog)
    setDrafts((old) => Object.fromEntries(list.map((contest) => [contest.id, old[contest.id] ?? contest.replacement_badge_category ?? ''])))
    setLoading(false)
  }, [sheetId])

  useEffect(() => {
    void refresh().catch((caught) => { setError(String(caught)); setLoading(false) })
  }, [refresh, catalogVersion])

  const linkedContests = contests.filter((contest) => contest.badge_sheet_id === sheetId)
  const unlinkedContests = contests.filter((contest) => contest.badge_sheet_id == null)
  const availableContests = contests.filter((contest) => contest.badge_sheet_id == null && contest.checkin_gid != null)

  async function save(contest: Contest) {
    if (!sheetId) return
    if (editing === contest.id && (drafts[contest.id] ?? '') === (contest.replacement_badge_category ?? '')) return
    const isNewLink = adding && newContestId === contest.id
    setBusy(contest.id); setError(''); setMessage('')
    try {
      await read<Contest>(await fetch('/api/admin/badges/links', {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify({ contest_id: contest.id, badge_sheet_id: sheetId,
          replacement_badge_category: drafts[contest.id] || null }),
      }))
      await refresh()
      setEditing(null); setAdding(false); setNewContestId('')
      onChanged?.()
      setMessage(t(isNewLink ? 'badgeContestLinked' : 'badgeReplacementCategoryUpdated', { name: contest.name }))
    } catch (caught) { setError(String(caught)) }
    finally { setBusy('') }
  }

  async function unlink(contest: Contest) {
    if (!window.confirm(t('unlinkBadgeConfirm', { name: contest.name }))) return
    setBusy(contest.id); setError(''); setMessage('')
    try {
      await read<Contest>(await fetch(`/api/admin/badges/links/${encodeURIComponent(contest.id)}/remove`, {
        method: 'POST', headers: { 'X-CSRF-Token': csrfToken },
      }))
      await refresh()
      setDrafts((old) => ({ ...old, [contest.id]: '' }))
      onChanged?.()
      setMessage(t('badgeUnlinked', { name: contest.name }))
    } catch (caught) { setError(String(caught)) }
    finally { setBusy('') }
  }

  return <section className="badge-links" aria-label={t('badgeLinksTitle')}>
    <div className="badge-section-heading"><h2>{t('badgeLinksTitle')}</h2>
      {sheetId && !loading && !adding && <button type="button" disabled={availableContests.length === 0} onClick={() => { setMessage(''); setAdding(true) }}>{t('addBadgeLink')}</button>}</div>
    {sheetId && !loading && availableContests.length === 0 && <p className="badge-link-hint">
      {contests.length === 0 ? t('noContestsForBadgeLinks') : unlinkedContests.length === 0 ? t('allContestsLinked') : t('configureCheckinToLink')}
    </p>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && <p role="status">{message}</p>}
    {loading ? <p>{t('loadingContests')}</p> : !sheetId ? <p>{t('badgeLinksNeedSheet')}</p> :
      <div className="badge-link-list">{linkedContests.length === 0 && <p>{t('noBadgeContestLinks')}</p>}{linkedContests.map((contest) => <article className="badge-link-row" key={contest.id}>
        <strong>{contest.name}</strong>
        {editing === contest.id ? <>
          <label>{t('automaticReplacementCategory')}<select data-draft value={drafts[contest.id] ?? ''} disabled={!!busy}
            onChange={(event) => setDrafts((old) => ({ ...old, [contest.id]: event.target.value }))}>
            <option value="">{t('notConfigured')}</option>{categories.map((category) => <option key={category.name} value={category.name}>{category.name}</option>)}
          </select></label>
          <div className="badge-link-actions"><button type="button" disabled={!!busy || (drafts[contest.id] ?? '') === (contest.replacement_badge_category ?? '')} onClick={() => void save(contest)}>{t('saveBadgeLink')}</button>
            <button type="button" disabled={!!busy} onClick={() => { setEditing(null); setDrafts((old) => ({ ...old, [contest.id]: contest.replacement_badge_category ?? '' })) }}>{t('cancel')}</button></div>
        </> : <>
          <span>{contest.replacement_badge_category ?? t('notConfigured')}</span>
          <div className="badge-link-actions"><button type="button" disabled={!!busy} onClick={() => { setMessage(''); setEditing(contest.id) }}>{t('editBadgeLink')}</button>
            <button type="button" disabled={!!busy} onClick={() => void unlink(contest)}>{t('unlinkContest')}</button></div>
        </>}
      </article>)}
      {adding && <form className="badge-link-add" onSubmit={(event) => { event.preventDefault(); const contest = availableContests.find((item) => item.id === newContestId); if (contest) void save(contest) }}>
        <label>{t('contestName')}<select value={newContestId} required onChange={(event) => setNewContestId(event.target.value)}>
          <option value="">{t('selectContestToLink')}</option>{availableContests.map((contest) => <option key={contest.id} value={contest.id}>{contest.name}</option>)}
        </select></label>
        <label>{t('automaticReplacementCategory')}<select data-draft value={drafts[newContestId] ?? ''} disabled={!newContestId}
          onChange={(event) => setDrafts((old) => ({ ...old, [newContestId]: event.target.value }))}>
          <option value="">{t('notConfigured')}</option>{categories.map((category) => <option key={category.name} value={category.name}>{category.name}</option>)}
        </select></label>
        <div><button type="submit" disabled={!!busy}>{t('linkContest')}</button>
          <button type="button" disabled={!!busy} onClick={() => { setAdding(false); setNewContestId('') }}>{t('cancel')}</button></div>
      </form>}</div>}
  </section>
}
