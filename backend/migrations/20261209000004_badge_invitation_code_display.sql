-- Legacy hash-only words remain valid until rotated. Only newly saved words
-- can be displayed to an authenticated admin.
ALTER TABLE badge_invitation_codes ADD COLUMN code_value TEXT;

-- Preserve existing audit rows and allow explicit correction of a badge grant
-- from printer back to registrar.
ALTER TABLE installation_access_audit DROP CONSTRAINT installation_access_audit_action_check;
ALTER TABLE installation_access_audit ADD CONSTRAINT installation_access_audit_action_check
    CHECK (action IN ('code_rotated', 'request_approved', 'request_rejected',
                     'grant_revoked', 'printer_promoted', 'printer_demoted',
                     'installation_revoked'));
