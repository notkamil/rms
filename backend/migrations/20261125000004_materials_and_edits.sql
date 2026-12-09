CREATE TABLE material_types (
    id UUID PRIMARY KEY,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    key TEXT NOT NULL CHECK (btrim(key) <> ''),
    display_name TEXT NOT NULL CHECK (btrim(display_name) <> ''),
    sort_order INTEGER NOT NULL DEFAULT 0,
    is_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    UNIQUE (contest_id, key),
    UNIQUE (id, contest_id)
);

INSERT INTO material_types (id, contest_id, key, display_name, sort_order)
SELECT gen_random_uuid(), b.contest_id, item.value, item.value, item.ordinality::INTEGER
FROM checkin_bindings b,
LATERAL jsonb_array_elements_text(b.column_mapping -> 'material_columns') WITH ORDINALITY AS item(value, ordinality);

CREATE TABLE registration_materials (
    registration_id UUID NOT NULL REFERENCES registrations (id) ON DELETE RESTRICT,
    material_type_id UUID NOT NULL REFERENCES material_types (id) ON DELETE RESTRICT,
    received BOOLEAN NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_by UUID NOT NULL,
    PRIMARY KEY (registration_id, material_type_id)
);

ALTER TABLE client_operations DROP CONSTRAINT client_operations_kind_check;
ALTER TABLE client_operations ADD CONSTRAINT client_operations_kind_check
    CHECK (kind IN ('registration.confirm', 'registration.edit', 'materials.receive'));

ALTER TABLE registration_audit DROP CONSTRAINT registration_audit_action_check;
ALTER TABLE registration_audit ADD CONSTRAINT registration_audit_action_check
    CHECK (action IN ('registration.confirm', 'registration.edit', 'materials.receive'));

ALTER TABLE participant_changes ADD COLUMN active BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE participant_changes DROP CONSTRAINT participant_changes_registration_id_slot_no_key;
CREATE UNIQUE INDEX participant_changes_active_slot_idx
    ON participant_changes (registration_id, slot_no) WHERE active;
