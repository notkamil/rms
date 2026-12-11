import { useState } from 'react'
import { t } from './i18n'
import { autoComment } from './teamSummary'
import { teamUrl } from './teamFilters'
import type { ParticipantChange, RegistrationState, Team } from './teamTypes'

type Result = { outcome: 'accepted' | 'conflict' | 'rejected'; reason?: string }
type SavePayload = { operation_id: string; before: RegistrationState; after: RegistrationState; organizer_comment_ack: boolean }

function stateOf(team: Team): RegistrationState {
  return {
    version: team.registration_version ?? 0,
    source_revision: team.source_revision,
    participant_changes: team.participant_changes.map((change) => ({
      slot_no: change.slot_no, kind: change.kind,
      ...(change.kind === 'absent' ? { absence_reason_text: change.absence_reason_text ?? '' } : {
        replacement_name: change.replacement_name ?? '', replacement_surname: change.replacement_surname ?? '',
        replacement_reason_text: change.replacement_reason_text ?? '',
      }),
    })),
    free_comment: team.free_comment,
    received_materials: [...team.received_materials],
  }
}

function draftChanges(team: Team) { return team.participant_changes.map((change) => ({ ...change })) }

export function TeamEditor({ contestId, team, detailUrl = teamUrl(contestId, {}, team.id), materialTypes, csrfToken, onDraftCleared, onSaved, onConflict }: {
  contestId: string; team: Team; detailUrl?: string; materialTypes: { key: string }[]; csrfToken: string
  onDraftCleared?: () => void; onSaved: (version: number) => void; onConflict?: () => void
}) {
  const [base, setBase] = useState(team)
  const [changes, setChanges] = useState<ParticipantChange[]>(() => draftChanges(team))
  const [materials, setMaterials] = useState<string[]>(() => [...team.received_materials])
  const [comment, setComment] = useState(team.free_comment)
  const [ack, setAck] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [pending, setPending] = useState<SavePayload | null>(null)
  const [serverConflict, setServerConflict] = useState(false)
  const newData = serverConflict || team.registration_version !== base.registration_version
    || team.source_revision !== base.source_revision || team.registration_id !== base.registration_id

  function loadLatest() {
    if (!window.confirm(t('teamDiscardDraftConfirm'))) return
    setBase(team)
    setChanges(draftChanges(team))
    setMaterials([...team.received_materials])
    setComment(team.free_comment)
    setAck(false)
    setError('')
    setPending(null)
    setServerConflict(false)
    onDraftCleared?.()
  }

  function update(slot: number, patch: Partial<ParticipantChange>) {
    setChanges((current) => current.map((change) => change.slot_no === slot ? { ...change, ...patch } : change))
    setPending(null)
  }

  function choose(slot: number, kind: 'unchanged' | 'absent' | 'replacement') {
    setChanges((current) => {
      const remaining = current.filter((change) => change.slot_no !== slot)
      if (kind === 'unchanged') return remaining
      return [...remaining, {
        slot_no: slot, kind, original_name_snapshot: base.slots[slot - 1] ?? '',
        absence_reason_text: kind === 'absent' ? '' : null, replacement_reason_text: null,
        replacement_name: null, replacement_surname: null,
      }]
    })
    setPending(null)
  }

  function payload(): SavePayload {
    const before = stateOf(base)
    const after: RegistrationState = {
      version: before.version + 1, source_revision: before.source_revision,
      participant_changes: changes.map((change) => ({
        slot_no: change.slot_no, kind: change.kind,
        ...(change.kind === 'absent' ? { absence_reason_text: change.absence_reason_text ?? '' } : {
          replacement_name: change.replacement_name ?? '', replacement_surname: change.replacement_surname ?? '',
          replacement_reason_text: change.replacement_reason_text ?? '',
        }),
      })),
      free_comment: comment, received_materials: materials,
    }
    return { operation_id: crypto.randomUUID(), before, after, organizer_comment_ack: ack }
  }

  async function save() {
    if ((newData && !pending) || busy) return
    const value = pending ?? payload()
    setPending(value)
    setBusy(true)
    setError('')
    try {
      const response = await fetch(`/api/admin/contests/${encodeURIComponent(contestId)}/teams/${encodeURIComponent(team.id)}/registration`, {
        method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify(value),
      })
      const result = await response.json() as Result
      if (result.outcome === 'accepted') { setPending(null); onSaved(value.after.version); return }
      if (result.outcome === 'conflict') {
        setServerConflict(true)
        setPending(null)
        onConflict?.()
        return
      }
      setPending(null)
      setError(`${t('teamSaveRejected')}: ${result.reason ?? `HTTP ${response.status}`}`)
    } catch {
      setError(t('teamSaveUncertain'))
    } finally { setBusy(false) }
  }

  const draftAutoComment = autoComment(changes.filter((change) => change.kind === 'absent'
    ? !!change.absence_reason_text?.trim()
    : !!(change.replacement_name?.trim() || change.replacement_surname?.trim())))
  return <form className="team-editor" onSubmit={(event) => { event.preventDefault(); void save() }}>
    <a href={detailUrl}>← {t('teamBackToDetails')}</a>
    <h2>{t(base.registration_id ? 'teamEdit' : 'teamRegister')}: {base.number} · {base.name}</h2>
    <p>{base.univ}</p>
    {newData && <div role="alert" className="team-update-banner"><span>{t('teamNewData')}</span>
      <button type="button" onClick={loadLatest}>{t('teamLoadLatest')}</button></div>}
    {error && <p role="alert" className="error">{error}</p>}
    {base.organizer_comment.trim() && <p className="team-organizer-comment">{t('teamsOrganizerComment')}: {base.organizer_comment}</p>}
    <div className="team-roster">{base.slots.map((slot, index) => {
      if (!slot) return null
      const slotNo = index + 1
      const change = changes.find((item) => item.slot_no === slotNo)
      return <div className={`team-person ${change?.kind ?? 'unchanged'}`} role="group" aria-label={t('teamContestant', { number: slotNo, name: slot })} key={slotNo}>
        <strong>{t('teamContestant', { number: slotNo, name: slot })}</strong>
        <label>{t('teamParticipation')}<select value={change?.kind ?? 'unchanged'} disabled={busy || !!pending} onChange={(event) => choose(slotNo, event.target.value as 'unchanged' | 'absent' | 'replacement')}>
          <option value="unchanged">{t('teamCompeting')}</option><option value="absent">{t('teamWillNotCompete')}</option>
          <option value="replacement">{t('teamReplacementOption')}</option>
        </select></label>
        {change?.kind === 'absent' && <label>{t('teamReasonRequired')}<input value={change.absence_reason_text ?? ''} required disabled={busy || !!pending} onChange={(event) => update(slotNo, { absence_reason_text: event.target.value })} /></label>}
        {change?.kind === 'replacement' && <>
          <label>{t('teamNewFirstName')}<input value={change.replacement_name ?? ''} disabled={busy || !!pending} onChange={(event) => update(slotNo, { replacement_name: event.target.value })} /></label>
          <label>{t('teamNewSurname')}<input value={change.replacement_surname ?? ''} disabled={busy || !!pending} onChange={(event) => update(slotNo, { replacement_surname: event.target.value })} /></label>
          <label>{t('teamReasonOptional')}<input value={change.replacement_reason_text ?? ''} disabled={busy || !!pending} onChange={(event) => update(slotNo, { replacement_reason_text: event.target.value })} /></label>
        </>}
      </div>
    })}</div>
    {draftAutoComment && <div className="team-registration-facts team-editor-preview">
      <p><span>{t('teamsAutoComment')}</span><strong className="team-comment">{draftAutoComment}</strong></p>
    </div>}
    <fieldset className="team-materials" disabled={busy || !!pending}><legend>{t('teamsReceivedMaterials')}</legend>
      {materialTypes.map((material) => <label key={material.key}><input type="checkbox" checked={materials.includes(material.key)} onChange={(event) => {
        setMaterials((current) => event.target.checked ? [...current, material.key] : current.filter((key) => key !== material.key))
        setPending(null)
      }} />{material.key}</label>)}
    </fieldset>
    <label className="team-editor-comment">{t('teamsRegistrarComment')}<textarea value={comment} disabled={busy || !!pending} onChange={(event) => { setComment(event.target.value); setPending(null) }} /></label>
    {!base.registration_id && base.organizer_comment.trim() && <label className="team-ack"><input type="checkbox" checked={ack} disabled={busy || !!pending} onChange={(event) => { setAck(event.target.checked); setPending(null) }} />{t('teamAckOrganizerComment')}</label>}
    <div className="team-editor-actions"><button type="submit" disabled={(newData && !pending) || busy || !csrfToken}>{busy ? t('teamSaving') : pending ? t('teamRetrySave') : t('teamSave')}</button>
      <a href={detailUrl}>{t('teamCancel')}</a></div>
  </form>
}
