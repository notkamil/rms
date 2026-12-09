CREATE TABLE operation_intake_clock (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    position BIGINT NOT NULL DEFAULT 0 CHECK (position >= 0)
);
INSERT INTO operation_intake_clock (singleton, position) VALUES (TRUE, 0);

CREATE TABLE operation_intake (
    position BIGINT PRIMARY KEY CHECK (position > 0),
    operation_id UUID NOT NULL UNIQUE,
    installation_id UUID NOT NULL REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    team_id UUID NOT NULL REFERENCES teams (id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK (kind IN ('registration.confirm', 'registration.edit', 'materials.update', 'registration.comment')),
    request_hash TEXT NOT NULL,
    request_payload JSONB NOT NULL,
    state TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'accepted', 'conflict', 'rejected')),
    response_payload JSONB,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    processed_at TIMESTAMPTZ
);
CREATE INDEX operation_intake_ready_idx ON operation_intake (position)
    WHERE state = 'queued';
