ALTER TABLE badge_sheets
    ADD COLUMN catalog_revision BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN catalog_applied_revision BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN catalog_sync_error TEXT;
