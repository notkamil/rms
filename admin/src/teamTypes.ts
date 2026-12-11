export type ParticipantChange = {
  slot_no: number
  kind: 'absent' | 'replacement'
  original_name_snapshot: string
  absence_reason_text: string | null
  replacement_reason_text: string | null
  replacement_name: string | null
  replacement_surname: string | null
}

export type Team = {
  id: string; number: string; name: string; univ: string; organizer_comment: string
  slots: (string | null)[]; source_revision: number; registration_id: string | null
  registration_version: number | null; free_comment: string
  participant_changes: ParticipantChange[]; received_materials: string[]; sheets_state: string | null
}

export type TeamSnapshot = {
  teams: Team[]
  material_types: { key: string }[]
  team_states?: Record<string, { admitted: boolean; disqualified: boolean; has_violation: boolean }>
}

export type RegistrationState = {
  version: number
  source_revision: number
  participant_changes: {
    slot_no: number; kind: 'absent' | 'replacement'; absence_reason_text?: string
    replacement_reason_text?: string; replacement_name?: string; replacement_surname?: string
  }[]
  free_comment: string
  received_materials: string[]
}
