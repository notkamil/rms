ALTER TABLE checkin_bindings
    ADD COLUMN source_sheet_gid BIGINT CHECK (source_sheet_gid >= 0);

ALTER TABLE registrar_installations
    ADD COLUMN public_code VARCHAR(4);

DO $$
BEGIN
    IF (SELECT count(*) FROM registrar_installations) > 10000 THEN
        RAISE EXCEPTION 'Four-digit installation codes are exhausted';
    END IF;
END $$;

WITH installations AS (
    SELECT id, row_number() OVER (ORDER BY id) AS position
    FROM registrar_installations
), codes AS (
    SELECT lpad(value::text, 4, '0') AS code,
           row_number() OVER (ORDER BY random()) AS position
    FROM generate_series(0, 9999) AS value
)
UPDATE registrar_installations AS installation
SET public_code = codes.code
FROM installations, codes
WHERE installation.id = installations.id
  AND installations.position = codes.position;

ALTER TABLE registrar_installations
    ALTER COLUMN public_code SET NOT NULL,
    ALTER COLUMN public_code SET DEFAULT lpad((floor(random() * 10000)::int)::text, 4, '0'),
    ADD CONSTRAINT registrar_installations_public_code_format
        CHECK (public_code ~ '^[0-9]{4}$'),
    ADD CONSTRAINT registrar_installations_public_code_unique UNIQUE (public_code);

ALTER TABLE badge_requests
    ADD COLUMN last_updated_by TEXT NOT NULL DEFAULT 'initial',
    ADD COLUMN row_updated_at TIMESTAMPTZ NOT NULL DEFAULT now();

UPDATE badge_requests
SET last_updated_by = COALESCE(created_by_name, 'initial'),
    row_updated_at = updated_at;
