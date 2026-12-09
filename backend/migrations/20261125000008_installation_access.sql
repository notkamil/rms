CREATE TABLE registrar_installations (
    id UUID PRIMARY KEY,
    display_name TEXT NOT NULL CHECK (NULLIF(btrim(display_name), '') IS NOT NULL),
    secret_hash TEXT NOT NULL UNIQUE CHECK (secret_hash ~ '^[0-9a-f]{64}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ
);

CREATE TABLE contest_invitation_codes (
    contest_id UUID PRIMARY KEY REFERENCES contests (id) ON DELETE RESTRICT,
    code_hash TEXT NOT NULL,
    updated_by UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE badge_invitation_codes (
    badge_sheet_id UUID PRIMARY KEY REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    code_hash TEXT NOT NULL,
    updated_by UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE contest_access_requests (
    id UUID PRIMARY KEY,
    installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    display_name_snapshot TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'approved', 'rejected')),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    reviewed_by UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    reviewed_at TIMESTAMPTZ,
    CHECK ((reviewed_by IS NULL AND reviewed_at IS NULL) = (state = 'pending'))
);
CREATE UNIQUE INDEX contest_access_one_pending ON contest_access_requests (installation_id, contest_id)
    WHERE state = 'pending';

CREATE TABLE badge_access_requests (
    id UUID PRIMARY KEY,
    installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    badge_sheet_id UUID NOT NULL REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    display_name_snapshot TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('pending', 'approved', 'rejected')),
    assigned_role TEXT CHECK (assigned_role IN ('requester', 'printer')),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    reviewed_by UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    reviewed_at TIMESTAMPTZ,
    CHECK ((reviewed_by IS NULL AND reviewed_at IS NULL) = (state = 'pending')),
    CHECK ((state = 'approved') = (assigned_role IS NOT NULL))
);
CREATE UNIQUE INDEX badge_access_one_pending ON badge_access_requests (installation_id, badge_sheet_id)
    WHERE state = 'pending';

CREATE TABLE contest_access_grants (
    id UUID PRIMARY KEY,
    installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    granted_by UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ,
    revoked_by UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT
);
CREATE UNIQUE INDEX contest_access_one_active_grant ON contest_access_grants (installation_id, contest_id)
    WHERE revoked_at IS NULL;

CREATE TABLE badge_access_grants (
    id UUID PRIMARY KEY,
    installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    badge_sheet_id UUID NOT NULL REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    role TEXT NOT NULL CHECK (role IN ('requester', 'printer')),
    granted_by UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at TIMESTAMPTZ,
    revoked_by UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT
);
CREATE UNIQUE INDEX badge_access_one_active_grant ON badge_access_grants (installation_id, badge_sheet_id)
    WHERE revoked_at IS NULL;

CREATE TABLE installation_access_audit (
    id UUID PRIMARY KEY,
    admin_id UUID NOT NULL REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('code_rotated', 'request_approved', 'request_rejected', 'grant_revoked', 'printer_promoted', 'installation_revoked')),
    resource_kind TEXT CHECK (resource_kind IN ('contest', 'badges')),
    resource_id UUID,
    installation_id UUID REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    request_id UUID,
    grant_id UUID,
    details JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((resource_kind IS NULL) = (resource_id IS NULL))
);
CREATE INDEX installation_access_audit_by_installation ON installation_access_audit (installation_id, created_at);
