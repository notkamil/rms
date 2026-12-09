CREATE TABLE display_time_settings (
    id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    offset_minutes INTEGER NOT NULL CHECK (
        offset_minutes BETWEEN -720 AND 840 AND offset_minutes % 15 = 0
    ),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_by UUID REFERENCES admin_accounts(id) ON DELETE RESTRICT
);

INSERT INTO display_time_settings (id, offset_minutes) VALUES (TRUE, 180);

CREATE TABLE display_time_audit (
    id UUID PRIMARY KEY,
    actor_id UUID NOT NULL REFERENCES admin_accounts(id) ON DELETE RESTRICT,
    before_minutes INTEGER NOT NULL,
    after_minutes INTEGER NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE teams ADD COLUMN initial_row_updated_at TIMESTAMPTZ;
UPDATE teams SET initial_row_updated_at = created_at;
