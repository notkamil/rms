ALTER TABLE change_events ALTER COLUMN operation_id DROP NOT NULL;
ALTER TABLE change_events ADD COLUMN event_kind TEXT NOT NULL DEFAULT 'registration.operation';
ALTER TABLE change_events DROP CONSTRAINT change_events_outcome_check;
ALTER TABLE change_events ADD CONSTRAINT change_events_outcome_check
    CHECK (outcome IN ('accepted', 'conflict', 'rejected', 'delivered', 'blocked'));
