-- The existing unique slot index only covers active changes. Include the
-- inactive ones without scanning every team's history for each snapshot.
CREATE INDEX participant_changes_snapshot_idx ON participant_changes (registration_id, slot_no, id);

-- One statement captures the same format for backfill and live writes.
-- Keep v1 independent of the session time zone and of future table columns.
CREATE VIEW registration_snapshot_v1 AS
SELECT t.contest_id, r.team_id, r.id AS registration_id, r.version,
    jsonb_build_object(
        'contest_id', t.contest_id,
        'team_id', r.team_id,
        'id', r.id,
        'version', r.version,
        'source_revision_at_registration', r.source_revision_at_registration,
        'organizer_comment_ack_hash', r.organizer_comment_ack_hash,
        'organizer_comment_ack_at', to_char(r.organizer_comment_ack_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
        'free_comment', r.free_comment,
        'registered_at', to_char(r.registered_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
        'created_by_kind', r.created_by_kind,
        'created_by_id', r.created_by_id,
        'last_changed_by_kind', r.last_changed_by_kind,
        'last_changed_by_id', r.last_changed_by_id,
        'created_at', to_char(r.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
        'updated_at', to_char(r.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
        'slots', COALESCE((
            SELECT jsonb_agg(jsonb_build_object(
                'team_id', s.team_id, 'slot_no', s.slot_no, 'original_name', s.original_name
            ) ORDER BY s.slot_no)
            FROM team_slots s WHERE s.team_id = r.team_id
        ), '[]'::jsonb),
        'participant_changes', COALESCE((
            SELECT jsonb_agg(jsonb_build_object(
                'id', p.id,
                'registration_id', p.registration_id,
                'slot_no', p.slot_no,
                'active', p.active,
                'kind', p.kind,
                'original_name_snapshot', p.original_name_snapshot,
                'absence_reason_code', p.absence_reason_code,
                'absence_reason_details', p.absence_reason_details,
                'absence_reason_text', p.absence_reason_text,
                'replacement_name', p.replacement_name,
                'replacement_surname', p.replacement_surname,
                'replacement_reason_text', p.replacement_reason_text,
                'updated_at', to_char(p.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
            ) ORDER BY p.slot_no, p.id)
            FROM participant_changes p WHERE p.registration_id = r.id
        ), '[]'::jsonb),
        'materials', COALESCE((
            SELECT jsonb_agg(jsonb_build_object(
                'registration_id', m.registration_id,
                'material_type_id', m.material_type_id,
                'key', mt.key,
                'received', m.received,
                'updated_at', to_char(m.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"'),
                'updated_by', m.updated_by,
                'updated_by_admin_id', m.updated_by_admin_id
            ) ORDER BY m.material_type_id)
            FROM registration_materials m
            JOIN material_types mt ON mt.id = m.material_type_id
            WHERE m.registration_id = r.id
        ), '[]'::jsonb)
    ) AS snapshot
FROM registrations r JOIN teams t ON t.id = r.team_id;
