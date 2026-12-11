-- A lost online rejection may be followed by confirmation of a physical
-- passage. Reserve that possibility only at the original decision, while the
-- caller's snapshot and reason for rejection are unambiguous.
CREATE TABLE admission_offline_receipts (
    operation_id UUID PRIMARY KEY REFERENCES client_operations (operation_id) ON DELETE RESTRICT,
    response_payload JSONB,
    received_at TIMESTAMPTZ,
    CHECK ((response_payload IS NULL) = (received_at IS NULL))
);
