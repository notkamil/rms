-- An absent binding means no event delivery. CHECK-IN retains its own mappings,
-- registration versions and independent outbox.
CREATE TABLE event_export_bindings (
    contest_id uuid PRIMARY KEY REFERENCES checkin_bindings(contest_id),
    spreadsheet_id text UNIQUE NOT NULL,
    binding_digest text NOT NULL,
    columns jsonb NOT NULL CHECK (jsonb_typeof(columns) = 'object' AND columns <> '{}'::jsonb),
    created_by uuid NOT NULL REFERENCES admin_accounts(id),
    created_at timestamptz NOT NULL DEFAULT now()
);

-- A null delivered sequence means initial delivery is pending. A non-null
-- observation pauses this team until the administrator reviews the edit.
CREATE TABLE event_export_outbox (
    contest_id uuid NOT NULL REFERENCES event_export_bindings(contest_id),
    team_id uuid PRIMARY KEY,
    desired_sequence bigint NOT NULL CHECK (desired_sequence >= 0),
    delivered_sequence bigint CHECK (delivered_sequence BETWEEN 0 AND desired_sequence),
    confirmed jsonb,
    attempted jsonb,
    observed jsonb,
    FOREIGN KEY (contest_id, team_id) REFERENCES teams(contest_id, id),
    CHECK ((delivered_sequence IS NULL) = (confirmed IS NULL))
);
CREATE INDEX event_export_teams ON event_export_outbox (contest_id);
