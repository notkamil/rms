CREATE TABLE contests (
    id UUID PRIMARY KEY,
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE teams (
    id UUID PRIMARY KEY,
    contest_id UUID NOT NULL REFERENCES contests (id) ON DELETE RESTRICT,
    number VARCHAR(3) NOT NULL CHECK (number ~ '^[0-9]{3}$'),
    univ TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL DEFAULT '',
    organizer_comment TEXT NOT NULL DEFAULT '',
    source_revision BIGINT NOT NULL CHECK (source_revision > 0),
    last_source_hash TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (contest_id, number)
);

CREATE TABLE team_slots (
    team_id UUID NOT NULL REFERENCES teams (id) ON DELETE RESTRICT,
    slot_no SMALLINT NOT NULL CHECK (slot_no BETWEEN 1 AND 3),
    original_name TEXT,
    PRIMARY KEY (team_id, slot_no)
);

CREATE TABLE registrations (
    id UUID PRIMARY KEY,
    team_id UUID NOT NULL UNIQUE REFERENCES teams (id) ON DELETE RESTRICT,
    source_revision_at_registration BIGINT NOT NULL CHECK (source_revision_at_registration > 0),
    organizer_comment_ack_hash TEXT,
    organizer_comment_ack_at TIMESTAMPTZ,
    free_comment TEXT NOT NULL DEFAULT '',
    version BIGINT NOT NULL DEFAULT 1 CHECK (version > 0),
    registered_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    created_by_kind TEXT NOT NULL CHECK (created_by_kind IN ('admin', 'registrar')),
    created_by_id UUID NOT NULL,
    last_changed_by_kind TEXT NOT NULL CHECK (last_changed_by_kind IN ('admin', 'registrar')),
    last_changed_by_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((organizer_comment_ack_hash IS NULL) = (organizer_comment_ack_at IS NULL))
);
