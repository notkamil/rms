CREATE TABLE change_feed_clock (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    position BIGINT NOT NULL DEFAULT 0 CHECK (position >= 0)
);

INSERT INTO change_feed_clock (singleton, position) VALUES (TRUE, 0);

CREATE TABLE change_events (
    position BIGINT PRIMARY KEY CHECK (position > 0),
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    team_id UUID NOT NULL REFERENCES teams (id) ON DELETE RESTRICT,
    operation_id UUID NOT NULL UNIQUE REFERENCES client_operations (operation_id) ON DELETE RESTRICT,
    outcome TEXT NOT NULL CHECK (outcome IN ('accepted', 'conflict', 'rejected')),
    registration_version BIGINT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX change_events_contest_position ON change_events (contest_id, position);
