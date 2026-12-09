CREATE TABLE badge_sheets (
    id UUID PRIMARY KEY,
    spreadsheet_id TEXT NOT NULL UNIQUE CHECK (btrim(spreadsheet_id) <> ''),
    sheet_gid BIGINT NOT NULL CHECK (sheet_gid >= 0),
    spreadsheet_url TEXT NOT NULL,
    column_mapping JSONB NOT NULL,
    mapping_version INTEGER NOT NULL DEFAULT 1 CHECK (mapping_version > 0),
    last_checked_at TIMESTAMPTZ,
    last_polled_at TIMESTAMPTZ
);

ALTER TABLE contests
    ADD COLUMN badge_sheet_id UUID REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    ADD COLUMN replacement_badge_category TEXT CHECK (replacement_badge_category IN
        ('Contestant', 'Contestant school', 'Coach', 'Guest', 'Staff', 'Judge', 'Judge school'));

ALTER TABLE checkin_bindings
    ADD COLUMN mapping_version INTEGER NOT NULL DEFAULT 1 CHECK (mapping_version > 0);

CREATE TABLE contest_config_audit (
    id UUID PRIMARY KEY,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    actor_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('checkin_config', 'badge_config', 'materials_config')),
    before_json JSONB,
    after_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
