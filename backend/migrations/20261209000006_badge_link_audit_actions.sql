ALTER TABLE contest_config_audit
    DROP CONSTRAINT contest_config_audit_action_check;

ALTER TABLE contest_config_audit
    ADD CONSTRAINT contest_config_audit_action_check
    CHECK (action IN ('checkin_config', 'badge_config', 'materials_config', 'badge_link', 'badge_unlink'));
