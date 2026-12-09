-- Existing Argon2 hashes cannot be reversed. Legacy codes remain valid until
-- rotated; only newly saved words can be displayed to authenticated admins.
ALTER TABLE contest_invitation_codes ADD COLUMN code_value TEXT;
