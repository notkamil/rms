import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import { TeamStateCard } from './TeamStateCard'
import { TeamEditor } from './TeamEditor'
import { autoComment } from './teamSummary'
import { t } from './i18n'
import type { Team, TeamSnapshot } from './teamTypes'
type Filter = 'all' | 'registered' | 'remaining'

function status(team: Team) {
  if (!team.registration_id) return t('teamsNotRegistered')
  return team.free_comment.trim() || team.participant_changes.length ? t('teamsRegisteredWithComment') : t('teamsRegistered')
}

export function Teams({ contestId, selectedTeamId, editing = false, displayOffsetMinutes, csrfToken, onDraftCleared }: {
  contestId: string; selectedTeamId?: string; editing?: boolean; displayOffsetMinutes: number
  csrfToken?: string; onDraftCleared?: () => void
}) {
  const [snapshot, setSnapshot] = useState<TeamSnapshot | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [search, setSearch] = useState('')
  const [filter, setFilter] = useState<Filter>('all')
  const [updatedAt, setUpdatedAt] = useState<number | null>(null)
  const [historyUpdatedAt, setHistoryUpdatedAt] = useState<{ teamId: string; value: number | null } | null>(null)
  const [refreshKey, setRefreshKey] = useState(0)
  const [saveNotice, setSaveNotice] = useState<{ teamId: string; version: number } | null>(null)
  const request = useRef<AbortController | null>(null)

  const refresh = useCallback(async (force = false) => {
    if (request.current && !force) return
    request.current?.abort()
    const controller = new AbortController()
    request.current = controller
    setLoading(true)
    try {
      const response = await fetch(`/api/admin/contests/${encodeURIComponent(contestId)}/teams`, { signal: controller.signal })
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const value = await response.json() as TeamSnapshot
      if (controller.signal.aborted) return
      setSnapshot(value)
      setUpdatedAt(Date.now())
      setRefreshKey((key) => key + 1)
      setError('')
    } catch {
      if (!controller.signal.aborted) setError(t('teamsLoadFailed'))
    } finally {
      if (request.current === controller) {
        request.current = null
        setLoading(false)
      }
    }
  }, [contestId])

  useEffect(() => {
    setSnapshot(null)
    setUpdatedAt(null)
    setError('')
    void refresh(true)
    const interval = window.setInterval(() => {
      if (document.visibilityState === 'visible') void refresh()
    }, 15_000)
    const onVisible = () => {
      if (document.visibilityState === 'visible') void refresh(true)
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      window.clearInterval(interval)
      document.removeEventListener('visibilitychange', onVisible)
      request.current?.abort()
      request.current = null
    }
  }, [refresh])

  useEffect(() => { setSaveNotice(null) }, [contestId, selectedTeamId])

  const onHistoryUpdatedAt = useCallback((value: number | null) => {
    if (selectedTeamId) setHistoryUpdatedAt({ teamId: selectedTeamId, value })
  }, [selectedTeamId])

  const teams = useMemo(() => {
    const needle = search.trim().toLocaleLowerCase()
    return (snapshot?.teams ?? []).filter((team) => {
      if (filter === 'registered' && !team.registration_id) return false
      if (filter === 'remaining' && team.registration_id) return false
      const fields = [team.number, team.name, team.univ, ...team.slots,
        ...team.participant_changes.flatMap((change) => [change.replacement_name, change.replacement_surname])]
      return !needle || fields.some((field) => field?.toLocaleLowerCase().includes(needle))
    })
  }, [snapshot, search, filter])

  const listUrl = `#/contests/${encodeURIComponent(contestId)}/teams`
  const selected = snapshot?.teams.find((team) => team.id === selectedTeamId)
  const savedTeam = selected && saveNotice?.teamId === selected.id
    && (selected.registration_version ?? 0) <= saveNotice.version
  const saveNoticeText = savedTeam
    ? selected.registration_version === saveNotice.version && selected.sheets_state === 'delivered'
      ? t('teamSavedDelivered')
      : selected.registration_version === saveNotice.version && selected.sheets_state === 'blocked'
        ? t('teamSavedBlocked')
        : t('teamSavedOnServer')
    : ''
  const displayedUpdatedAt = selected
    ? historyUpdatedAt?.teamId === selected.id && historyUpdatedAt.value !== null && updatedAt !== null
      ? Math.min(updatedAt, historyUpdatedAt.value) : null
    : updatedAt
  const toolbar = <div className="dashboard-toolbar">
    <p>{displayedUpdatedAt === null ? t('overviewAutoUpdate')
      : `${t('overviewUpdated', { time: displayTime(displayedUpdatedAt, displayOffsetMinutes) })} · ${t('overviewAutoUpdate')}`}</p>
    <button type="button" onClick={() => void refresh(true)} disabled={loading}>{t('overviewRefresh')}</button>
  </div>

  if (!snapshot) return <section className="contest-teams">{toolbar}
    {error && <p role="alert" className="error">{error}</p>}
    {loading && <p>{t('teamsLoading')}</p>}
  </section>
  if (selectedTeamId && !selected) return <section className="contest-teams">{toolbar}
    {error && <p role="alert" className="error">{error}</p>}
    <a href={listUrl}>← {t('teamsTitle')}</a><p>{t('teamNotFound')}</p>
  </section>

  if (selected && editing) return <section className="contest-teams team-edit-page">
    {toolbar}
    {error && <p role="alert" className="error">{t('overviewRefreshFailed')}</p>}
    <TeamEditor key={selected.id} contestId={contestId} team={selected} materialTypes={snapshot.material_types}
      csrfToken={csrfToken ?? ''} onDraftCleared={onDraftCleared} onConflict={() => void refresh(true)} onSaved={(version) => {
        setSaveNotice({ teamId: selected.id, version })
        onDraftCleared?.()
        void refresh(true)
        window.location.hash = `${listUrl}/${encodeURIComponent(selected.id)}`
      }} />
  </section>

  if (selected) return <section className="contest-teams team-detail">
    {toolbar}
    {error && <p role="alert" className="error">{t('overviewRefreshFailed')}</p>}
    {saveNoticeText && <p role="status" className="team-save-notice">{saveNoticeText}</p>}
    <a href={listUrl}>← {t('teamsTitle')}</a>
    <a className="team-edit-link" href={`${listUrl}/${encodeURIComponent(selected.id)}/edit`}>{t(selected.registration_id ? 'teamEdit' : 'teamRegister')}</a>
    <div className="team-detail-heading"><h2>{selected.number} · {selected.name}</h2><p>{selected.univ}</p></div>
    <div className="team-roster">{selected.slots.map((slot, index) => {
      const change = selected.participant_changes.find((item) => item.slot_no === index + 1)
      return <div key={index} className={`team-person ${!selected.registration_id ? 'unregistered' : change?.kind ?? 'unchanged'}`}>
        <strong>{t('teamContestant', { number: index + 1, name: slot || t('teamEmptySlot') })}</strong>
        {change?.kind === 'absent' && <p>{t('teamAbsent', { reason: change.absence_reason_text ?? '' })}</p>}
        {change?.kind === 'replacement' && <p>{t('teamReplacement', { name: [change.replacement_name, change.replacement_surname].filter(Boolean).join(' '), reason: change.replacement_reason_text ? ` (${change.replacement_reason_text})` : '' })}</p>}
      </div>
    })}</div>
    {selected.registration_id ? <div className="team-registration-facts">
      <p><span>{t('teamsReceivedMaterials')}</span><strong>{selected.received_materials.length ? selected.received_materials.join(', ') : t('overviewNoMaterials')}</strong></p>
      <p><span>{t('teamsAutoComment')}</span><strong className="team-comment">{autoComment(selected.participant_changes) || t('overviewNoMaterials')}</strong></p>
      <p><span>{t('teamsRegistrarComment')}</span><strong className="team-comment">{selected.free_comment || t('overviewNoMaterials')}</strong></p>
      <p><span>{t('fieldStatus')}</span><strong>{status(selected)}</strong></p>
    </div> : <p>{t('teamsNotRegistered')}</p>}
    {selected.organizer_comment.trim() && <p className="team-organizer-comment">{t('teamsOrganizerComment')}: {selected.organizer_comment}</p>}
    <TeamStateCard key={selected.id} contestId={contestId} teamId={selected.id} displayOffsetMinutes={displayOffsetMinutes}
      csrfToken={csrfToken} onRefresh={() => void refresh(true)} refreshKey={refreshKey} onUpdatedAt={onHistoryUpdatedAt} />
  </section>

  return <section className="contest-teams">
    {toolbar}
    {error && <p role="alert" className="error">{t('overviewRefreshFailed')}</p>}
    <label className="team-search">{t('teamsSearchLabel')}<input type="search" value={search} onChange={(event) => setSearch(event.target.value)} placeholder={t('teamsSearchPlaceholder')} /></label>
    <div className="team-filters" aria-label={t('teamsFilterLabel')}>
      {(['all', 'registered', 'remaining'] as const).map((value) => <button key={value} type="button" className={filter === value ? 'selected' : ''} aria-pressed={filter === value} onClick={() => setFilter(value)}>{t(({ all: 'teamsFilterAll', registered: 'teamsFilterRegistered', remaining: 'teamsFilterRemaining' } as const)[value])}</button>)}
    </div>
    {teams.length === 0 ? <p>{t('teamsEmpty')}</p> : <div className="team-list">{teams.map((team) => <a key={team.id} className={`team-list-card ${team.registration_id ? (team.free_comment.trim() || team.participant_changes.length ? 'with-comment' : 'registered') : ''}`} href={`${listUrl}/${encodeURIComponent(team.id)}`}>
      <strong>{team.number} · {team.name}</strong><span>{team.univ}</span><small>{status(team)}</small>
    </a>)}</div>}
  </section>
}
