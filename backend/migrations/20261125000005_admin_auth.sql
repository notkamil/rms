CREATE TABLE admin_accounts (
    id UUID PRIMARY KEY,
    username TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    is_superadmin BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    disabled_at TIMESTAMPTZ,
    CHECK (NOT is_superadmin OR disabled_at IS NULL)
);

CREATE UNIQUE INDEX admin_accounts_username_unique ON admin_accounts (lower(username));
CREATE UNIQUE INDEX admin_accounts_one_superadmin ON admin_accounts (is_superadmin) WHERE is_superadmin;

CREATE TABLE admin_sessions (
    id UUID PRIMARY KEY,
    admin_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    token_hash TEXT NOT NULL UNIQUE,
    csrf_token TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ
);

CREATE INDEX admin_sessions_active_admin ON admin_sessions (admin_id) WHERE revoked_at IS NULL;

CREATE TABLE admin_account_audit (
    id UUID PRIMARY KEY,
    actor_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    target_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('bootstrap', 'created', 'password_changed', 'disabled')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
