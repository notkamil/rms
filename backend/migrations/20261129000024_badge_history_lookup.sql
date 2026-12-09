CREATE INDEX badge_request_audit_by_request_time
    ON badge_request_audit (badge_request_id, created_at, id);
