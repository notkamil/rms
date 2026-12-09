ALTER TABLE badge_requests
    ADD COLUMN observed_status TEXT CHECK (observed_status IN ('Pending', 'Accepted', 'Printed', 'Rejected', 'Cancelled')),
    ADD COLUMN observed_at TIMESTAMPTZ;

UPDATE badge_requests r
SET observed_status = r.status, observed_at = COALESCE(o.last_delivered_at, r.updated_at)
FROM badge_outbox o
WHERE o.badge_request_id = r.id AND o.state = 'delivered';

ALTER TABLE badge_outbox
    ADD COLUMN desired_status TEXT CHECK (desired_status IN ('Pending', 'Accepted', 'Printed', 'Rejected', 'Cancelled'));

UPDATE badge_outbox o SET desired_status = r.status
FROM badge_requests r WHERE r.id = o.badge_request_id;

ALTER TABLE badge_outbox ALTER COLUMN desired_status SET NOT NULL;
ALTER TABLE badge_outbox ALTER COLUMN desired_status SET DEFAULT 'Pending';

CREATE TABLE badge_status_actions (
    id UUID PRIMARY KEY,
    badge_request_id UUID NOT NULL REFERENCES badge_requests (id) ON DELETE RESTRICT,
    actor_installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('accept', 'reject', 'cancel', 'print_confirm')),
    expected_version BIGINT NOT NULL CHECK (expected_version > 0),
    resulting_version BIGINT NOT NULL CHECK (resulting_version > expected_version),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX badge_status_actions_by_request ON badge_status_actions (badge_request_id, created_at);

ALTER TABLE badge_request_audit DROP CONSTRAINT badge_request_audit_action_check;
ALTER TABLE badge_request_audit ADD CONSTRAINT badge_request_audit_action_check
    CHECK (action IN ('created', 'historical_import', 'status_changed', 'cancelled', 'sheet_observed'));
