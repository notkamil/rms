CREATE TABLE checkin_bindings (
    contest_id UUID PRIMARY KEY REFERENCES contests (id) ON DELETE RESTRICT,
    spreadsheet_id TEXT NOT NULL UNIQUE CHECK (btrim(spreadsheet_id) <> ''),
    sheet_gid BIGINT NOT NULL CHECK (sheet_gid >= 0),
    spreadsheet_url TEXT NOT NULL,
    column_mapping JSONB NOT NULL,
    header_row INTEGER NOT NULL DEFAULT 1 CHECK (header_row > 0),
    last_checked_at TIMESTAMPTZ,
    last_imported_at TIMESTAMPTZ
);
