ALTER TABLE sheets_outbox
    ADD COLUMN last_delivered_at TIMESTAMPTZ;

UPDATE sheets_outbox
SET last_delivered_at = updated_at
WHERE delivered_version > 0 AND state = 'delivered';
