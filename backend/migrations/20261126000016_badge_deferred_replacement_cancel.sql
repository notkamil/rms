ALTER TABLE badge_requests
    ADD COLUMN cancel_after_delivery BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN cancel_after_delivery_actor_id UUID REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    ADD CONSTRAINT badge_deferred_cancel_actor_check
        CHECK (cancel_after_delivery = (cancel_after_delivery_actor_id IS NOT NULL));

ALTER TABLE badge_request_audit DROP CONSTRAINT badge_request_audit_action_check;
ALTER TABLE badge_request_audit ADD CONSTRAINT badge_request_audit_action_check
    CHECK (action IN ('created', 'historical_import', 'status_changed', 'cancelled',
                     'sheet_observed', 'cancel_queued', 'cancel_skipped'));
