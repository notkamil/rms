ALTER TABLE participant_changes
    ADD COLUMN absence_reason_text TEXT,
    ADD COLUMN replacement_reason_text TEXT;

UPDATE participant_changes
SET absence_reason_text = CASE absence_reason_code
    WHEN 'ill' THEN 'Ill'
    WHEN 'not_coming' THEN 'Will not attend'
    WHEN 'unknown' THEN 'Unknown'
    WHEN 'other' THEN 'Other'
END || CASE
    WHEN NULLIF(btrim(absence_reason_details), '') IS NULL THEN ''
    ELSE ': ' || btrim(absence_reason_details)
END
WHERE kind = 'absent';

ALTER TABLE participant_changes DROP CONSTRAINT participant_changes_check;
ALTER TABLE participant_changes ADD CONSTRAINT participant_changes_text_reason_check CHECK (
    (kind = 'absent' AND NULLIF(btrim(absence_reason_text), '') IS NOT NULL
        AND replacement_reason_text IS NULL AND replacement_name IS NULL AND replacement_surname IS NULL)
    OR
    (kind = 'replacement' AND absence_reason_text IS NULL
        AND (NULLIF(btrim(replacement_name), '') IS NOT NULL
            OR NULLIF(btrim(replacement_surname), '') IS NOT NULL))
);

ALTER TABLE client_operations DROP CONSTRAINT client_operations_kind_check;
ALTER TABLE client_operations ADD CONSTRAINT client_operations_kind_check CHECK
    (kind IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update', 'comment.update'));

ALTER TABLE registration_audit DROP CONSTRAINT registration_audit_action_check;
ALTER TABLE registration_audit ADD CONSTRAINT registration_audit_action_check CHECK
    (action IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update', 'comment.update'));
