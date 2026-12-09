CREATE TABLE client_operations (
    operation_id UUID PRIMARY KEY,
    installation_id UUID NOT NULL,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    team_id UUID NOT NULL REFERENCES teams (id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK (kind = 'registration.confirm'),
    request_hash TEXT NOT NULL,
    request_payload JSONB NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('accepted', 'conflict', 'rejected')),
    response_payload JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE registration_audit (
    id UUID PRIMARY KEY,
    registration_id UUID NOT NULL REFERENCES registrations (id) ON DELETE RESTRICT,
    operation_id UUID NOT NULL UNIQUE REFERENCES client_operations (operation_id) ON DELETE RESTRICT,
    actor_installation_id UUID NOT NULL,
    action TEXT NOT NULL CHECK (action = 'registration.confirm'),
    before_state JSONB,
    after_state JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE sheets_outbox (
    id UUID PRIMARY KEY,
    contest_id UUID NOT NULL REFERENCES checkin_bindings (contest_id) ON DELETE RESTRICT,
    team_id UUID NOT NULL UNIQUE REFERENCES teams (id) ON DELETE RESTRICT,
    desired_version BIGINT NOT NULL CHECK (desired_version > 0),
    delivered_version BIGINT NOT NULL DEFAULT 0 CHECK (delivered_version >= 0),
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'inflight', 'delivered', 'blocked')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    lease_until TIMESTAMPTZ,
    last_error TEXT,
    last_delivered_projection JSONB,
    conflict_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (delivered_version <= desired_version)
);

CREATE TABLE sheets_conflicts (
    id UUID PRIMARY KEY,
    outbox_id UUID NOT NULL REFERENCES sheets_outbox (id) ON DELETE RESTRICT,
    kind TEXT NOT NULL CHECK (kind = 'checkin_external'),
    previous_projection JSONB,
    observed_projection JSONB NOT NULL,
    desired_projection JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    resolved_at TIMESTAMPTZ
);

ALTER TABLE sheets_outbox
    ADD CONSTRAINT sheets_outbox_conflict_fk FOREIGN KEY (conflict_id)
    REFERENCES sheets_conflicts (id) ON DELETE RESTRICT;

CREATE INDEX sheets_outbox_ready_idx ON sheets_outbox (next_attempt_at, created_at)
    WHERE state IN ('pending', 'inflight');
