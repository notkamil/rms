CREATE TABLE badge_catalog_audit (
    id UUID PRIMARY KEY,
    badge_sheet_id UUID NOT NULL REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    actor_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    before_json JSONB NOT NULL,
    after_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
