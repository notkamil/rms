CREATE TABLE badge_categories (
    id UUID PRIMARY KEY,
    badge_sheet_id UUID NOT NULL REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    name TEXT NOT NULL CHECK (btrim(name) <> ''),
    color_hex TEXT NOT NULL CHECK (color_hex ~ '^#[0-9A-Fa-f]{6}$'),
    sort_order INTEGER NOT NULL DEFAULT 0,
    UNIQUE (badge_sheet_id, name),
    UNIQUE (id, badge_sheet_id)
);

INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order)
SELECT gen_random_uuid(), bs.id, seed.name, seed.color_hex, seed.sort_order
FROM badge_sheets bs CROSS JOIN (VALUES
    ('Contestant', '#B72D20', 0),
    ('Contestant school', '#F4AAF5', 1),
    ('Judge', '#5085C5', 2),
    ('Judge school', '#810087', 3),
    ('Staff', '#3DBB6B', 4),
    ('Coach', '#FFB916', 5),
    ('Guest', '#FFB916', 6)
) AS seed(name, color_hex, sort_order);

ALTER TABLE contests DROP CONSTRAINT contests_replacement_badge_category_check;

CREATE TABLE badge_requests (
    id UUID PRIMARY KEY,
    badge_sheet_id UUID NOT NULL REFERENCES badge_sheets (id) ON DELETE RESTRICT,
    contest_id UUID REFERENCES contests (id) ON DELETE RESTRICT,
    source TEXT NOT NULL CHECK (source IN ('manual', 'replacement')),
    participant_change_id UUID REFERENCES participant_changes (id) ON DELETE RESTRICT,
    category_id UUID NOT NULL,
    number TEXT,
    name TEXT,
    surname TEXT,
    univ TEXT,
    team TEXT,
    status TEXT NOT NULL CHECK (status IN ('Pending', 'Accepted', 'Printed', 'Rejected', 'Cancelled')),
    version BIGINT NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by UUID REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    created_by_name TEXT,
    contest_name_snapshot TEXT,
    historical BOOLEAN NOT NULL DEFAULT FALSE,
    request_hash TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (category_id, badge_sheet_id) REFERENCES badge_categories (id, badge_sheet_id) ON DELETE RESTRICT,
    CHECK ((source = 'manual' AND participant_change_id IS NULL)
        OR (source = 'replacement' AND (participant_change_id IS NOT NULL OR historical))),
    CHECK (historical OR NULLIF(btrim(COALESCE(name, '')), '') IS NOT NULL
        OR NULLIF(btrim(COALESCE(surname, '')), '') IS NOT NULL)
);
CREATE INDEX badge_requests_by_author ON badge_requests (created_by, created_at DESC, id DESC);
CREATE INDEX badge_requests_by_sheet ON badge_requests (badge_sheet_id, created_at DESC, id DESC);

CREATE TABLE badge_outbox (
    id UUID PRIMARY KEY,
    badge_request_id UUID NOT NULL UNIQUE REFERENCES badge_requests (id) ON DELETE RESTRICT,
    state TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'inflight', 'delivered', 'blocked')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    lease_until TIMESTAMPTZ,
    last_error TEXT,
    last_delivered_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX badge_outbox_ready ON badge_outbox (next_attempt_at, created_at)
    WHERE state IN ('pending', 'inflight');

CREATE TABLE badge_request_audit (
    id UUID PRIMARY KEY,
    badge_request_id UUID NOT NULL REFERENCES badge_requests (id) ON DELETE RESTRICT,
    action TEXT NOT NULL CHECK (action IN ('created', 'historical_import', 'status_changed', 'cancelled')),
    actor_installation_id UUID REFERENCES registrar_installations (id) ON DELETE RESTRICT,
    before_state JSONB,
    after_state JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
