CREATE TABLE participant_changes (
    id UUID PRIMARY KEY,
    registration_id UUID NOT NULL REFERENCES registrations (id) ON DELETE RESTRICT,
    slot_no SMALLINT NOT NULL CHECK (slot_no BETWEEN 1 AND 3),
    kind TEXT NOT NULL CHECK (kind IN ('absent', 'replacement')),
    original_name_snapshot TEXT NOT NULL CHECK (btrim(original_name_snapshot) <> ''),
    absence_reason_code TEXT CHECK (absence_reason_code IN ('ill', 'not_coming', 'unknown', 'other')),
    absence_reason_details TEXT,
    replacement_name TEXT,
    replacement_surname TEXT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (registration_id, slot_no),
    CHECK (
        (kind = 'absent' AND absence_reason_code IS NOT NULL
            AND replacement_name IS NULL AND replacement_surname IS NULL)
        OR
        (kind = 'replacement' AND absence_reason_code IS NULL AND absence_reason_details IS NULL
            AND (NULLIF(btrim(replacement_name), '') IS NOT NULL
                OR NULLIF(btrim(replacement_surname), '') IS NOT NULL))
    )
);
