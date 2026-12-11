-- Older approvals and inserts retain registrar access. Existing active devices
-- can also mark admission when the administrator enables it for their contest.
ALTER TABLE contest_access_grants
    ADD COLUMN permissions TEXT[] NOT NULL DEFAULT ARRAY['registration'],
    ADD CONSTRAINT contest_access_permissions_check CHECK (
        permissions IN (ARRAY['registration'], ARRAY['hall_admission'],
                        ARRAY['registration','hall_admission'])
    );

UPDATE contest_access_grants
SET permissions = ARRAY['registration', 'hall_admission']
WHERE revoked_at IS NULL;

ALTER TABLE installation_access_audit DROP CONSTRAINT installation_access_audit_action_check;
ALTER TABLE installation_access_audit ADD CONSTRAINT installation_access_audit_action_check
    CHECK (action IN ('code_rotated', 'request_approved', 'request_rejected',
                     'grant_revoked', 'printer_promoted', 'printer_demoted',
                     'installation_revoked', 'permissions_changed'));
