ALTER TABLE contests
    ADD COLUMN hall_admission_enabled BOOLEAN NOT NULL DEFAULT FALSE;

CREATE FUNCTION forbid_hall_admission_disable() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'Hall admission cannot be disabled once enabled'
        USING ERRCODE = 'check_violation';
END;
$$;

CREATE TRIGGER irreversible_hall_admission
    BEFORE UPDATE ON contests
    FOR EACH ROW
    WHEN (OLD.hall_admission_enabled AND NOT NEW.hall_admission_enabled)
    EXECUTE FUNCTION forbid_hall_admission_disable();
