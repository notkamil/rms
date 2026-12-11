import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { displayTime } from './displayTime'
import { TeamStateCard } from './TeamStateCard'
import { TeamEditor } from './TeamEditor'
import { autoComment } from './teamSummary'
import { t } from './i18n'
import type { Team, TeamSnapshot } from './teamTypes'
import { parseTeamFilters, teamUrl, type TeamFilters } from './teamFilters'

function status(team: Team) {
  if (!team.registration_id) return t('teamsNotRegistered')
  return team.free_comment.trim() || team.participant_changes.length ? t('teamsRegisteredWithComment') : t('teamsRegistered')
}

export function Teams({ contestId, teamQuery = '', selectedTeamId, editing = false, displayOffsetMinutes, csrfToken, onDraftCleared }: {
  contestId: string; teamQuery?: string; selectedTeamId?: string; editing?: boolean; displayOffsetMinutes: number
  csrfToken?: string; onDraftCleared?: () => void
}) {
  const [snapshot, setSnapshot] = useState<TeamSnapshot | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [search, setSearch] = useState('')
  const [filters, setFilters] = useState(() => parseTeamFilters(teamQuery))
  useEffect(() => { setFilters(parseTeamFilters(teamQuery)) }, [teamQuery])

  function changeFilters(change: TeamFilters) {
    const next = { ...filters, ...change }
    setFilters(next)
    window.location.hash = teamUrl(contestId, next)
  }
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
      const flags = snapshot?.team_states?.[team.id]
      if (filters.registered !== undefined && Boolean(team.registration_id) !== filters.registered) return false
      if (filters.admitted !== undefined && flags?.admitted !== filters.admitted) return false
      if (filters.disqualified !== undefined && flags?.disqualified !== filters.disqualified) return false
      if (filters.violation && !flags?.has_violation) return false
      const fields = [team.number, team.name, team.univ, ...team.slots,
        ...team.participant_changes.flatMap((change) => [change.replacement_name, change.replacement_surname])]
      return !needle || fields.some((field) => field?.toLocaleLowerCase().includes(needle))
    })
  }, [snapshot, search, filters])

  const listUrl = teamUrl(contestId, filters)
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
      detailUrl={teamUrl(contestId, filters, selected.id)} csrfToken={csrfToken ?? ''} onDraftCleared={onDraftCleared} onConflict={() => void refresh(true)} onSaved={(version) => {
        setSaveNotice({ teamId: selected.id, version })
        onDraftCleared?.()
        void refresh(true)
        window.location.hash = teamUrl(contestId, filters, selected.id)
      }} />
  </section>

  if (selected) return <section className="contest-teams team-detail">
    {toolbar}
    {error && <p role="alert" className="error">{t('overviewRefreshFailed')}</p>}
    {saveNoticeText && <p role="status" className="team-save-notice">{saveNoticeText}</p>}
    <a href={listUrl}>← {t('teamsTitle')}</a>
    <a className="team-edit-link" href={teamUrl(contestId, filters, selected.id, true)}>{t(selected.registration_id ? 'teamEdit' : 'teamRegister')}</a>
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
      <div role="group" aria-label={t('teamRegistrationState')}>
        {([['teamsFilterAll', undefined], ['teamsFilterRegistered', true], ['teamsFilterRemaining', false]] as const).map(([label, value]) =>
          <button key={label} type="button" className={filters.registered === value ? 'selected' : ''}
            aria-pressed={filters.registered === value} onClick={() => changeFilters({ registered: value })}>{t(label)}</button>)}
      </div>
      {([['admitted', 'teamHallAdmission', 'teamAdmitted', 'teamNotAdmitted'],
        ['disqualified', 'teamDisqualification', 'teamDisqualified', 'teamNoDisqualification']] as const).map(([key, label, yes, no]) =>
        <label key={key}>{t(label)}
          <select value={String(filters[key] ?? '')} onChange={({ target }) =>
            changeFilters({ [key]: target.value === '' ? undefined : target.value === 'true' })}>
            <option value="">{t('teamsFilterAll')}</option>
            <option value="true">{t(yes)}</option>
            <option value="false">{t(no)}</option>
          </select>
        </label>)}
      {(filters.violation || Object.values(snapshot.team_states ?? {}).some(state => state.has_violation)) &&
        <label className="violation-filter"><input type="checkbox" checked={Boolean(filters.violation)}
          onChange={({ target }) => changeFilters({ violation: target.checked || undefined })} />{t('overviewViolations')}</label>}
    </div>
    {teams.length === 0 ? <p>{t('teamsEmpty')}</p> : <div className="team-list">{teams.map((team) => <a key={team.id} className={`team-list-card ${team.registration_id ? (team.free_comment.trim() || team.participant_changes.length ? 'with-comment' : 'registered') : ''}`} href={teamUrl(contestId, filters, team.id)}>
      <strong>{team.number} · {team.name}</strong><span>{team.univ}</span><small>{status(team)}</small>
      {snapshot.team_states?.[team.id] && <small>{t(snapshot.team_states[team.id].admitted ? 'teamAdmitted' : 'teamNotAdmitted')}</small>}
      {snapshot.team_states?.[team.id]?.has_violation && <strong className="error">{t('teamViolationTitle')}</strong>}
      {snapshot.team_states?.[team.id]?.disqualified && <strong className="error">{t('teamDisqualified')}</strong>}
    </a>)}</div>}
  </section>
}
