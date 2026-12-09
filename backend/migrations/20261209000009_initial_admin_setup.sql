CREATE TABLE admin_initial_setup (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    token_hash TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    consumed_at TIMESTAMPTZ
);

CREATE TABLE google_credential_events (
    id UUID PRIMARY KEY,
    actor_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    service_account_email TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE badge_setup_audit (
    id UUID PRIMARY KEY,
    badge_sheet_id UUID NOT NULL REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    actor_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    after_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
