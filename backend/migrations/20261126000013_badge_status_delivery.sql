ALTER TABLE badge_outbox
    ADD COLUMN desired_version BIGINT NOT NULL DEFAULT 1 CHECK (desired_version > 0),
    ADD COLUMN delivered_version BIGINT NOT NULL DEFAULT 0 CHECK (delivered_version >= 0),
    ADD COLUMN last_delivered_status TEXT;

UPDATE badge_outbox
SET delivered_version = 1,
    last_delivered_status = 'Pending'
WHERE state = 'delivered';

ALTER TABLE badge_outbox
    ADD CONSTRAINT badge_outbox_version_order CHECK (delivered_version <= desired_version);
