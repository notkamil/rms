CREATE TABLE sync_conflicts (
    id UUID PRIMARY KEY,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    team_id UUID NOT NULL REFERENCES teams (id) ON DELETE RESTRICT,
    operation_id UUID NOT NULL UNIQUE REFERENCES client_operations (operation_id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK (kind = 'device_device'),
    base_snapshot JSONB NOT NULL,
    current_snapshot JSONB NOT NULL,
    proposed_snapshot JSONB NOT NULL,
    author_installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    author_name TEXT NOT NULL,
    current_author_kind TEXT CHECK (current_author_kind IN ('registrar', 'admin')),
    current_author_id UUID,
    current_author_name TEXT,
    current_accepted_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_at TIMESTAMPTZ,
    resolved_by_kind TEXT CHECK (resolved_by_kind IN ('registrar', 'admin')),
    resolved_by_id UUID,
    resolution_operation_id UUID UNIQUE REFERENCES client_operations (operation_id) ON DELETE RESTRICT,
    resolution JSONB,
    CHECK ((resolved_at IS NULL) = (resolution_operation_id IS NULL)),
    CHECK ((resolved_at IS NULL) = (resolution IS NULL))
);
CREATE UNIQUE INDEX sync_conflicts_one_unresolved_per_team ON sync_conflicts (team_id)
    WHERE resolved_at IS NULL;
CREATE INDEX sync_conflicts_unresolved_by_contest ON sync_conflicts (contest_id, created_at)
    WHERE resolved_at IS NULL;

ALTER TABLE client_operations DROP CONSTRAINT client_operations_kind_check;
ALTER TABLE client_operations ADD CONSTRAINT client_operations_kind_check CHECK
    (kind IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update', 'comment.update', 'conflict.resolve'));
ALTER TABLE client_operations ALTER COLUMN installation_id DROP NOT NULL;
ALTER TABLE client_operations ADD COLUMN actor_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT;
ALTER TABLE client_operations ADD CONSTRAINT client_operations_exact_actor CHECK
    ((installation_id IS NULL) <> (actor_admin_id IS NULL));

ALTER TABLE registration_audit DROP CONSTRAINT registration_audit_action_check;
ALTER TABLE registration_audit ADD CONSTRAINT registration_audit_action_check CHECK
    (action IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update', 'comment.update', 'conflict.resolve'));
ALTER TABLE registration_audit ALTER COLUMN actor_installation_id DROP NOT NULL;
ALTER TABLE registration_audit ADD COLUMN actor_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT;
ALTER TABLE registration_audit ADD CONSTRAINT registration_audit_exact_actor CHECK
    ((actor_installation_id IS NULL) <> (actor_admin_id IS NULL));

ALTER TABLE registration_materials ALTER COLUMN updated_by DROP NOT NULL;
ALTER TABLE registration_materials ADD COLUMN updated_by_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT;
ALTER TABLE registration_materials ADD CONSTRAINT registration_materials_exact_actor CHECK
    ((updated_by IS NULL) <> (updated_by_admin_id IS NULL));

ALTER TABLE badge_request_audit ADD COLUMN actor_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT;
ALTER TABLE badge_requests ADD COLUMN cancel_after_delivery_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT;
ALTER TABLE badge_requests DROP CONSTRAINT badge_deferred_cancel_actor_check;
ALTER TABLE badge_requests ADD CONSTRAINT badge_deferred_cancel_actor_check CHECK
    (cancel_after_delivery = ((cancel_after_delivery_actor_id IS NOT NULL) OR (cancel_after_delivery_admin_id IS NOT NULL))
    AND NOT (cancel_after_delivery_actor_id IS NOT NULL AND cancel_after_delivery_admin_id IS NOT NULL));
