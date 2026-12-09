ALTER TABLE sheets_outbox
    ADD COLUMN approved_observed_projection JSONB;

ALTER TABLE sheets_conflicts
    ADD COLUMN resolved_by_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    ADD COLUMN resolution_action TEXT CHECK (resolution_action IN ('keep_postgresql', 'apply_manual')),
    ADD COLUMN resolution_registration_version BIGINT,
    ADD COLUMN resolution_sheet_projection JSONB;

ALTER TABLE registration_audit DROP CONSTRAINT registration_audit_action_check;
ALTER TABLE registration_audit ADD CONSTRAINT registration_audit_action_check CHECK
    (action IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update', 'comment.update', 'conflict.resolve', 'sheets.manual_reconcile'));

ALTER TABLE client_operations DROP CONSTRAINT client_operations_kind_check;
ALTER TABLE client_operations ADD CONSTRAINT client_operations_kind_check CHECK
    (kind IN ('registration.confirm', 'registration.edit', 'materials.receive', 'materials.update', 'comment.update', 'conflict.resolve', 'sheets.manual_reconcile'));
