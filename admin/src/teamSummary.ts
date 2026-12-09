import type { ParticipantChange } from './teamTypes'

export function autoComment(changes: ParticipantChange[]) {
  return changes.map((change) => {
    if (change.kind === 'absent') return `Not competing: ${change.original_name_snapshot} (${change.absence_reason_text ?? ''})`
    const name = [change.replacement_name, change.replacement_surname].filter(Boolean).join(' ')
    return `Replacement: ${change.original_name_snapshot} → ${name}${change.replacement_reason_text ? ` (${change.replacement_reason_text})` : ''}`
  }).join('\n')
}
