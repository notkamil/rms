ALTER TABLE client_operations DROP CONSTRAINT client_operations_kind_check;
ALTER TABLE client_operations ADD CONSTRAINT client_operations_kind_check CHECK
    (kind IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update',
              'comment.update', 'conflict.resolve', 'sheets.manual_reconcile',
              'disqualification.apply', 'disqualification.lift', 'admission.mark', 'admission.cancel'));

-- Effective event IDs let consumers reuse original actors and action times.
-- The team sequence, never a client clock, determines the current state.
CREATE VIEW team_action_state AS
SELECT t.contest_id, t.id AS team_id,
       COALESCE(s.last_sequence, 0) AS last_sequence,
       admission.id AS admission_id, ban.id AS disqualification_id,
       COALESCE(s.cancellation_sequence, 0) AS cancellation_sequence,
       EXISTS (
           SELECT 1 FROM team_events v
           WHERE v.team_id = t.id AND v.kind = 'admission.marked'
             AND v.sequence > COALESCE(s.cancellation_sequence, 0)
             AND v.payload->>'disqualification_id' = ban.id::text
             AND v.payload->>'late' IS DISTINCT FROM 'true'
       ) AS has_violation
FROM teams t
CROSS JOIN LATERAL (
    SELECT max(sequence) AS last_sequence,
           max(sequence) FILTER (WHERE kind IN ('disqualification.applied', 'disqualification.lifted')) AS ban_sequence,
           max(sequence) FILTER (WHERE kind = 'admission.cancelled') AS cancellation_sequence,
           max(sequence) FILTER (WHERE kind = 'admission.marked' AND payload->>'late' IS DISTINCT FROM 'true') AS admission_sequence
    FROM team_events WHERE team_id = t.id
) s
LEFT JOIN team_events ban ON ban.team_id = t.id AND ban.sequence = s.ban_sequence
    AND ban.kind = 'disqualification.applied'
LEFT JOIN team_events admission ON admission.team_id = t.id AND admission.sequence = s.admission_sequence
    AND s.admission_sequence > COALESCE(s.cancellation_sequence, 0);
