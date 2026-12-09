-- A pre-existing TEST BADGES row can have a blank Source. Keep that fact explicit.
ALTER TABLE badge_requests DROP CONSTRAINT badge_requests_source_check;
ALTER TABLE badge_requests ADD CONSTRAINT badge_requests_source_check
    CHECK (source IN ('manual', 'replacement', 'unknown'));
ALTER TABLE badge_requests DROP CONSTRAINT badge_requests_check;
ALTER TABLE badge_requests ADD CONSTRAINT badge_requests_origin_check
    CHECK ((source = 'manual' AND participant_change_id IS NULL)
        OR (source = 'replacement' AND (participant_change_id IS NOT NULL OR historical))
        OR (source = 'unknown' AND historical AND participant_change_id IS NULL));
