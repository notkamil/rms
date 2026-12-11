-- The composite reference prevents assigning an event to another contest.
ALTER TABLE teams ADD UNIQUE (contest_id, id);

CREATE TABLE team_events (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    contest_id UUID NOT NULL,
    team_id UUID NOT NULL,
    sequence BIGINT NOT NULL CHECK (sequence > 0),
    kind TEXT NOT NULL CHECK (btrim(kind) <> ''),
    format_version SMALLINT NOT NULL CHECK (format_version > 0),
    operation_id UUID UNIQUE,
    actor_kind TEXT NOT NULL CHECK (btrim(actor_kind) <> ''),
    actor_id UUID,
    occurred_at TIMESTAMPTZ NOT NULL,
    received_at TIMESTAMPTZ NOT NULL,
    time_source TEXT NOT NULL CHECK (time_source IN ('device', 'server', 'migration')),
    payload JSONB NOT NULL CHECK (jsonb_typeof(payload) = 'object'),
    FOREIGN KEY (contest_id, team_id) REFERENCES teams (contest_id, id) ON DELETE RESTRICT,
    UNIQUE (team_id, sequence),
    CHECK (time_source = 'device' OR occurred_at = received_at),
    CHECK (
        (kind = 'registration.initial' AND sequence = 1 AND time_source = 'migration'
         AND operation_id IS NULL AND actor_kind = 'system' AND actor_id IS NULL)
        OR
        (kind <> 'registration.initial' AND time_source <> 'migration'
         AND operation_id IS NOT NULL AND actor_id IS NOT NULL)
    )
);

-- Transfer only the known current state. The original actors, timestamps and
-- version belong to the snapshot. Migration itself is a system action.
INSERT INTO team_events (contest_id, team_id, sequence, kind, format_version,
                         actor_kind, occurred_at, received_at, time_source, payload)
SELECT contest_id, team_id, 1, 'registration.initial', 1,
       'system', now(), now(), 'migration',
       jsonb_build_object('operation_kind', 'migration', 'snapshot', snapshot)
FROM registration_snapshot_v1;

CREATE FUNCTION forbid_team_event_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'Team events are immutable' USING ERRCODE = '55000';
END;
$$;
CREATE TRIGGER immutable_team_events
    BEFORE UPDATE OR DELETE OR TRUNCATE ON team_events
    FOR EACH STATEMENT EXECUTE FUNCTION forbid_team_event_mutation();
