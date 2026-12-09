ALTER TABLE badge_requests
    ADD COLUMN created_by_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT;

ALTER TABLE badge_status_actions
    ALTER COLUMN actor_installation_id DROP NOT NULL,
    ADD COLUMN actor_admin_id UUID REFERENCES admin_accounts (id) ON DELETE RESTRICT,
    ADD CONSTRAINT badge_status_actions_exact_actor CHECK
        ((actor_installation_id IS NULL) <> (actor_admin_id IS NULL));
