import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { t } from './i18n'
import { displayTime, INITIAL_DISPLAY_OFFSET_MINUTES } from './displayTime'

type ParticipantChange = {
  slot_no: number
  kind: string | null
  absence_reason_code?: string | null
  absence_reason_details?: string | null
  absence_reason_text: string | null
  replacement_reason_text: string | null
  replacement_name: string | null
  replacement_surname: string | null
}

type RegistrationSnapshot = {
  version: number
  source_revision: number
  participant_changes: ParticipantChange[]
  free_comment: string
  received_materials: string[]
}

type Actor = { kind: string; id: string | null; name: string }

type RegistrationConflict = {
  id: string
  contest_id: string
  team_id: string
  team_number: string
  operation_id: string
  kind: string
  base_snapshot: RegistrationSnapshot
  current_snapshot: RegistrationSnapshot
  proposed_snapshot: RegistrationSnapshot
  author: Actor
  current_author: Actor | null
  current_accepted_at: string | null
  created_at: string
  resolved_at: string | null
  resolution_operation_id: string | null
  source_context: { team_name: string; university: string; slots: [string | null, string | null, string | null] }
}

type FieldKey = 'free_comment' | 'received_materials' | `${number}.${Exclude<keyof ParticipantChange, 'slot_no'>}`
type FieldValue = string | string[] | null
type FieldChoice = '' | 'current' | 'proposed' | 'manual'
type FieldRow = { key: FieldKey; label: string; base: FieldValue; current: FieldValue; proposed: FieldValue }
type FieldSelection = { choice: FieldChoice; manual: string }

const participantFields: { key: Exclude<keyof ParticipantChange, 'slot_no'>; label: string }[] = [
  { key: 'kind', label: 'Change' },
  { key: 'absence_reason_code', label: 'Absence reason code' },
  { key: 'absence_reason_details', label: 'Absence reason details' },
  { key: 'absence_reason_text', label: 'Absence reason' },
  { key: 'replacement_reason_text', label: 'Replacement reason' },
  { key: 'replacement_name', label: 'Replacement name' },
  { key: 'replacement_surname', label: 'Replacement surname' },
]

function slot(snapshot: RegistrationSnapshot, slotNo: number): ParticipantChange | undefined {
  return snapshot.participant_changes.find((change) => change.slot_no === slotNo)
}

function fieldRows(conflict: RegistrationConflict): FieldRow[] {
  const { base_snapshot: base, current_snapshot: current, proposed_snapshot: proposed } = conflict
  const rows: FieldRow[] = [
    { key: 'free_comment', label: 'Volunteer comment', base: base.free_comment, current: current.free_comment, proposed: proposed.free_comment },
    { key: 'received_materials', label: 'Received materials', base: base.received_materials, current: current.received_materials, proposed: proposed.received_materials },
  ]
  for (let slotNo = 1; slotNo <= 3; slotNo += 1) {
    for (const field of participantFields) {
      rows.push({
        key: `${slotNo}.${field.key}`, label: `Contestant ${slotNo} · ${field.label}`,
        base: slot(base, slotNo)?.[field.key] ?? null,
        current: slot(current, slotNo)?.[field.key] ?? null,
        proposed: slot(proposed, slotNo)?.[field.key] ?? null,
      })
    }
  }
  return rows
}

function displayValue(value: FieldValue): string {
  if (Array.isArray(value)) return value.join(', ') || '—'
  return value === null || value === '' ? '—' : value
}

function same(left: FieldValue, right: FieldValue): boolean {
  return JSON.stringify(left) === JSON.stringify(right)
}

function chosenSnapshot(conflict: RegistrationConflict, rows: FieldRow[], selections: Record<string, FieldSelection>): RegistrationSnapshot {
  const values = Object.fromEntries(rows.map((row) => {
    const selection = selections[row.key]
    if (!selection || selection.choice === 'current') return [row.key, row.current]
    if (selection.choice === 'proposed') return [row.key, row.proposed]
    if (row.key === 'received_materials') return [row.key, selection.manual.split(/\r?\n/).map((part) => part.trim()).filter(Boolean)]
    if (row.key === 'free_comment') return [row.key, selection.manual]
    return [row.key, selection.manual.trim() || null]
  })) as Record<FieldKey, FieldValue>
  const changes: ParticipantChange[] = []
  for (let slotNo = 1; slotNo <= 3; slotNo += 1) {
    const kind = values[`${slotNo}.kind`] as string | null
    if (!kind) continue
    changes.push({
      slot_no: slotNo,
      kind,
      absence_reason_code: values[`${slotNo}.absence_reason_code`] as string | null,
      absence_reason_details: values[`${slotNo}.absence_reason_details`] as string | null,
      absence_reason_text: values[`${slotNo}.absence_reason_text`] as string | null,
      replacement_reason_text: values[`${slotNo}.replacement_reason_text`] as string | null,
      replacement_name: values[`${slotNo}.replacement_name`] as string | null,
      replacement_surname: values[`${slotNo}.replacement_surname`] as string | null,
    })
  }
  return {
    version: conflict.current_snapshot.version,
    source_revision: conflict.current_snapshot.source_revision,
    free_comment: values.free_comment as string,
    received_materials: values.received_materials as string[],
    participant_changes: changes,
  }
}

function invalidResolution(snapshot: RegistrationSnapshot, context: RegistrationConflict['source_context']): string | null {
  if (new Set(snapshot.received_materials).size !== snapshot.received_materials.length) return t('conflictDuplicateMaterial')
  const filled = (value: string | null | undefined) => Boolean(value?.trim())
  for (const change of snapshot.participant_changes) {
    const slot = change.slot_no
    if (!filled(context.slots[slot - 1])) return t('conflictEmptySlot', { slot })
    const code = change.absence_reason_code
    if (code && !['ill', 'not_coming', 'unknown', 'other'].includes(code)) return t('conflictInvalidReasonCode', { slot })
    if (change.kind === 'absent') {
      if (!filled(change.absence_reason_text) && !code) return t('conflictAbsenceReasonRequired', { slot })
      if (filled(change.replacement_name) || filled(change.replacement_surname) || filled(change.replacement_reason_text)
        || (filled(change.absence_reason_text) && code)
        || (filled(change.absence_reason_details) && !code)) return t('conflictIncompatibleAbsence', { slot })
    } else if (change.kind === 'replacement') {
      if (!filled(change.replacement_name) && !filled(change.replacement_surname)) return t('conflictReplacementNameRequired', { slot })
      if (filled(change.absence_reason_text) || code || filled(change.absence_reason_details)) return t('conflictIncompatibleReplacement', { slot })
    } else return t('conflictInvalidChangeKind', { slot })
  }
  return null
}

function serverRejection(reason: string | undefined): string {
  switch (reason) {
    case 'invalid_material_type': return t('conflictInvalidMaterial')
    case 'after_snapshot_mismatch': return t('conflictSnapshotMismatch')
    case 'invalid_absence_fields': return t('conflictIncompatibleAbsence', { slot: '?' })
    case 'invalid_replacement_fields': return t('conflictIncompatibleReplacement', { slot: '?' })
    case 'absence_reason_required': return t('conflictAbsenceReasonRequired', { slot: '?' })
    case 'empty_slot_change': return t('conflictEmptySlot', { slot: '?' })
    case 'duplicate_material': return t('conflictDuplicateMaterial')
    default: return t('registrationConflictResolveFailed')
  }
}

export function RegistrationConflicts({ csrfToken, displayOffsetMinutes = INITIAL_DISPLAY_OFFSET_MINUTES, contestId,
  autoLoad = false, refreshKey, onCountChange, onResolved }: {
  csrfToken: string; displayOffsetMinutes?: number; contestId?: string
  autoLoad?: boolean; refreshKey?: number; onCountChange?: (count: number | null) => void; onResolved?: () => void
}) {
  const [items, setItems] = useState<RegistrationConflict[] | null>(null)
  const [selected, setSelected] = useState<RegistrationConflict | null>(null)
  const [selections, setSelections] = useState<Record<string, FieldSelection>>({})
  const [loading, setLoading] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [message, setMessage] = useState('')

  function choose(key: FieldKey, next: FieldSelection) {
    setSelections((old) => ({ ...old, [key]: next }))
    setError('')
  }

  const load = useCallback(async () => {
    setLoading(true)
    try {
      const response = await fetch('/api/admin/registration-conflicts')
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      const loaded = await response.json() as RegistrationConflict[]
      const visible = contestId ? loaded.filter((item) => item.contest_id === contestId) : loaded
      setItems(visible)
      onCountChange?.(visible.length)
      setError('')
    } catch {
      setItems(null)
      onCountChange?.(null)
      setError(t('registrationConflictLoadFailed'))
    }
    finally { setLoading(false) }
  }, [contestId, onCountChange])

  useEffect(() => { if (autoLoad) void load() }, [autoLoad, load, refreshKey])

  async function open(id: string) {
    setLoading(true)
    try {
      const response = await fetch(`/api/admin/registration-conflicts/${encodeURIComponent(id)}`)
      if (!response.ok) throw new Error(`HTTP ${response.status}`)
      setSelected(await response.json() as RegistrationConflict)
      setSelections({})
      setMessage('')
      setError('')
    } catch { setError(t('registrationConflictLoadFailed')) }
    finally { setLoading(false) }
  }

  async function resolve(event: FormEvent) {
    event.preventDefault()
    if (!selected) return
    const snapshot = chosenSnapshot(selected, fieldRows(selected), selections)
    if (invalidResolution(snapshot, selected.source_context)) return
    setSaving(true)
    setError('')
    setMessage('')
    try {
      const response = await fetch(`/api/admin/registration-conflicts/${encodeURIComponent(selected.id)}/resolve`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrfToken },
        body: JSON.stringify({
          operation_id: crypto.randomUUID(),
          expected_current_version: selected.current_snapshot.version,
          chosen_snapshot: snapshot,
        }),
      })
      if (!response.ok) {
        if (response.status === 409) {
          await open(selected.id)
          throw new Error('stale')
        }
        if (response.status === 422) {
          const result = await response.json() as { reason?: string }
          throw new Error(serverRejection(result.reason))
        }
        throw new Error(`HTTP ${response.status}`)
      }
      const result = await response.json() as { outcome: string; reason?: string }
      if (result.outcome !== 'accepted') throw new Error(serverRejection(result.reason))
      setSelected(null)
      setSelections({})
      setMessage(t('registrationConflictResolved'))
      await load()
      onResolved?.()
    } catch (cause) { setError(cause instanceof Error && cause.message === 'stale'
      ? t('registrationConflictStale') : cause instanceof Error && cause.message.startsWith('HTTP ')
        ? t('registrationConflictResolveFailed') : cause instanceof Error ? cause.message : t('registrationConflictResolveFailed')) }
    finally { setSaving(false) }
  }

  const rows = selected ? fieldRows(selected) : []
  const missingChoices = rows.some((row) => !same(row.current, row.proposed) && !selections[row.key]?.choice)
  const chosen = selected && !missingChoices ? chosenSnapshot(selected, rows, selections) : null
  const validationError = selected && chosen ? invalidResolution(chosen, selected.source_context) : null
  const time = (value: string | null) => value ? displayTime(Date.parse(value), displayOffsetMinutes) : t('never')

  return <section className="registration-conflicts" aria-label={t('registrationConflictsTitle')}>
    <h3>{t('registrationConflictsTitle')}</h3>
    {!autoLoad && <button type="button" onClick={() => void load()} disabled={loading || saving}>{t('loadRegistrationConflicts')}</button>}
    {error && <p role="alert" className="error">{error}</p>}
    {message && <p role="status">{message}</p>}
    {items && (items.length === 0 ? <p>{t('noRegistrationConflicts')}</p> : <ul>{items.map((item) => <li key={item.id}>
      <button type="button" onClick={() => void open(item.id)} disabled={loading || saving}>
        {t('registrationConflictSummary', { team: item.team_number, author: item.author.name, time: time(item.created_at) })}
      </button>
    </li>)}</ul>)}
    {selected && <form onSubmit={(event) => void resolve(event)}>
      <h4>{t('registrationConflictTeam', { team: selected.team_number })}</h4>
      <p>{t('registrationConflictSourceTeam', { name: selected.source_context.team_name || '—', university: selected.source_context.university || '—' })}</p>
      <p>{selected.source_context.slots.map((name, index) => t('registrationConflictSourceSlot', { slot: index + 1, name: name || '—' })).join(' · ')}</p>
      <p>{t('registrationConflictPhoneAuthor', { name: selected.author.name })} · {t('registrationConflictCurrentAuthor', { name: selected.current_author?.name ?? t('unknown') })}</p>
      <p>{t('registrationConflictBaseVersion', { version: selected.base_snapshot.version })} · {t('registrationConflictCurrentVersion', { version: selected.current_snapshot.version })} · {t('registrationConflictCurrentEditTime', { time: time(selected.current_accepted_at) })}</p>
      <p>{t('registrationConflictProposedVersion', { version: selected.proposed_snapshot.version })} · {t('registrationConflictSourceRevisions', {
        base: selected.base_snapshot.source_revision, current: selected.current_snapshot.source_revision, proposed: selected.proposed_snapshot.source_revision,
      })}</p>
      <p>{t('registrationConflictOperationId', { id: selected.operation_id })}</p>
      <p>{t('registrationConflictInstruction')}</p>
      {missingChoices && <p>{t('conflictChooseAllDifferences')}</p>}
      {validationError && <p role="alert" className="error">{validationError}</p>}
      <div className="table-scroll"><table className="conflict-table"><thead><tr>
        <th>{t('conflictField')}</th><th>{t('conflictBase')}</th><th>{t('conflictCurrent')}</th><th>{t('conflictProposed')}</th><th>{t('conflictChoice')}</th>
      </tr></thead><tbody>{rows.map((row) => {
        const different = !same(row.current, row.proposed)
        const selection = selections[row.key] ?? { choice: different ? '' : 'current', manual: '' }
        return <tr key={row.key} className={different ? 'conflict-different' : ''}>
          <th scope="row">{row.label}</th>
          <td>{displayValue(row.base)}</td>
          <td>{displayValue(row.current)}</td>
          <td>{displayValue(row.proposed)}</td>
          <td><label className="conflict-choice-label">{row.label} · {t('conflictChoice')}
            <select value={selection.choice} onChange={(event) => choose(row.key, { ...selection, choice: event.target.value as FieldChoice })}>
              {different && <option value="">{t('conflictSelectValue')}</option>}
              <option value="current">{t('conflictUseServer')}</option>
              <option value="proposed">{t('conflictUsePhone')}</option>
              <option value="manual">{t('conflictEnterValue')}</option>
            </select></label>
            {selection.choice === 'manual' && <label>{t('conflictManualValue', { field: row.label })}
              {row.key === 'received_materials' ? <textarea value={selection.manual}
                placeholder={t('conflictMaterialLines')}
                onChange={(event) => choose(row.key, { choice: 'manual', manual: event.target.value })} />
                : row.key.endsWith('.kind') ? <select value={selection.manual}
                  onChange={(event) => choose(row.key, { choice: 'manual', manual: event.target.value })}>
                  <option value="">{t('conflictNoChange')}</option>
                  <option value="absent">{t('conflictAbsent')}</option>
                  <option value="replacement">{t('conflictReplacement')}</option>
                </select>
                  : row.key.endsWith('.absence_reason_code') ? <select value={selection.manual}
                    onChange={(event) => choose(row.key, { choice: 'manual', manual: event.target.value })}>
                    <option value="">{t('conflictNoReasonCode')}</option>
                    <option value="ill">Ill</option><option value="not_coming">Not coming</option>
                    <option value="unknown">Unknown</option><option value="other">Other</option>
                  </select>
                  : <input value={selection.manual}
                    onChange={(event) => choose(row.key, { choice: 'manual', manual: event.target.value })} />}
            </label>}
          </td>
        </tr>
      })}</tbody></table></div>
      <p>{t('registrationConflictId', { id: selected.id })} · {t('registrationConflictContestId', { id: selected.contest_id })}</p>
      <button type="submit" disabled={saving || loading || missingChoices || Boolean(validationError)}>{saving ? t('registrationConflictResolving') : t('registrationConflictResolve')}</button>
      <button type="button" onClick={() => setSelected(null)} disabled={saving}>{t('cancel')}</button>
    </form>}
  </section>
}
