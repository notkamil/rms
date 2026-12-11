-- A running contest can have registration versions that the remaining audit
-- cannot explain. Never use the audit to fill gaps in the initial events.
INSERT INTO registrar_installations (id, display_name, public_code, secret_hash)
SELECT gen_random_uuid(), 'Registrar ' || code, code,
       encode(sha256(convert_to(repeat(code, 16), 'UTF8')), 'hex')
FROM (VALUES ('1111'), ('2222')) AS devices(code);

INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
VALUES (gen_random_uuid(), 'TEST_BADGES', 0, 'https://example.invalid/badges', '{}');
INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex)
SELECT gen_random_uuid(), id, 'Contestant', '#B72D20' FROM badge_sheets;
INSERT INTO contests (id, name, badge_sheet_id, replacement_badge_category)
SELECT gen_random_uuid(), contest, id, 'Contestant'
FROM badge_sheets CROSS JOIN (VALUES ('Round A'), ('Round B')) AS rounds(contest);
INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
SELECT id, 'TEST_' || id, 0, 'https://example.invalid/checkin',
       '{"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3",
         "registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":["pack"]}'
FROM contests;

INSERT INTO contest_access_grants
    (id, installation_id, contest_id, granted_by, revoked_at, revoked_by)
SELECT gen_random_uuid(), i.id, c.id, a.id,
       CASE WHEN i.public_code = '2222' THEN now() END,
       CASE WHEN i.public_code = '2222' THEN a.id END
FROM registrar_installations i CROSS JOIN contests c CROSS JOIN admin_accounts a;
INSERT INTO badge_access_grants
    (id, installation_id, badge_sheet_id, role, granted_by, revoked_at, revoked_by)
SELECT gen_random_uuid(), i.id, b.id, 'registrar', a.id,
       CASE WHEN i.public_code = '2222' THEN now() END,
       CASE WHEN i.public_code = '2222' THEN a.id END
FROM registrar_installations i CROSS JOIN badge_sheets b CROSS JOIN admin_accounts a;

INSERT INTO teams (id, contest_id, number, univ, name, source_revision, organizer_comment)
SELECT gen_random_uuid(), c.id, lpad(n::text, 3, '0'), 'University ' || n, c.name || ' team ' || n,
       1 + n % 3, CASE WHEN n % 4 = 0 THEN 'Check documents' ELSE '' END
FROM contests c CROSS JOIN generate_series(1, 180) n;
INSERT INTO team_slots (team_id, slot_no, original_name)
SELECT t.id, s, CASE WHEN s <> 3 THEN t.name || ' member ' || s END
FROM teams t CROSS JOIN generate_series(1, 3) s;

INSERT INTO registrations
    (id, team_id, version, source_revision_at_registration, organizer_comment_ack_hash,
     organizer_comment_ack_at, free_comment, created_by_kind, created_by_id, last_changed_by_kind,
     last_changed_by_id, registered_at, created_at, updated_at)
SELECT gen_random_uuid(), t.id, 1 + t.number::int % 4, source_revision,
       CASE WHEN organizer_comment <> '' THEN encode(sha256(convert_to(organizer_comment, 'UTF8')), 'hex') END,
       CASE WHEN organizer_comment <> '' THEN TIMESTAMPTZ '2026-12-01 09:30:11.123456+03' END,
       CASE WHEN t.number::int % 6 = 0 THEN 'Проверено ' || t.name ELSE '' END,
       'registrar', i.id, CASE WHEN t.number::int % 2 = 1 THEN 'admin' ELSE 'registrar' END,
       CASE WHEN t.number::int % 2 = 1 THEN a.id ELSE i.id END,
       '2026-12-01 09:30:12.345678+03', '2026-12-01 09:30:12.345679+03',
       TIMESTAMPTZ '2026-12-01 09:31:00+03' + t.number::int * interval '1 second'
FROM teams t CROSS JOIN registrar_installations i CROSS JOIN admin_accounts a
WHERE i.public_code = '1111' AND t.number::int % 5 <> 0;

INSERT INTO participant_changes
    (id, registration_id, slot_no, kind, original_name_snapshot,
     absence_reason_code, absence_reason_details, absence_reason_text)
SELECT gen_random_uuid(), r.id, 1, 'absent', 'Earlier name ' || t.name, 'other', 'delay', 'Other: delay'
FROM registrations r JOIN teams t ON t.id = r.team_id WHERE t.number::int % 3 = 0;
INSERT INTO participant_changes
    (id, registration_id, slot_no, kind, original_name_snapshot,
     active, replacement_name, replacement_surname, replacement_reason_text)
SELECT gen_random_uuid(), r.id, 2, 'replacement', t.name || ' member 2',
       active, CASE WHEN active THEN 'Robin' ELSE 'Sam' END, t.number, 'Travel'
FROM registrations r JOIN teams t ON t.id = r.team_id CROSS JOIN (VALUES (false), (true)) states(active)
WHERE t.number::int % 7 = 0 AND (active OR r.version > 1);
INSERT INTO material_types (id, contest_id, key, display_name)
SELECT gen_random_uuid(), id, 'pack', 'Pack' FROM contests;
INSERT INTO registration_materials
    (registration_id, material_type_id, received, updated_by, updated_by_admin_id)
SELECT r.id, m.id, t.number::int % 3 <> 0,
       CASE WHEN r.last_changed_by_kind = 'registrar' THEN r.last_changed_by_id END,
       CASE WHEN r.last_changed_by_kind = 'admin' THEN r.last_changed_by_id END
FROM registrations r JOIN teams t ON t.id = r.team_id JOIN material_types m ON m.contest_id = t.contest_id;

INSERT INTO badge_requests
    (id, badge_sheet_id, contest_id, source, participant_change_id, category_id, number, name,
     surname, status, created_by, created_by_name, contest_name_snapshot)
SELECT gen_random_uuid(), c.badge_sheet_id, c.id, 'replacement', p.id, b.id, t.number,
       p.replacement_name, p.replacement_surname, CASE WHEN p.active THEN 'Pending' ELSE 'Cancelled' END,
       r.created_by_id, 'Registrar 1111', c.name
FROM participant_changes p JOIN registrations r ON r.id = p.registration_id
JOIN teams t ON t.id = r.team_id JOIN contests c ON c.id = t.contest_id
JOIN badge_categories b ON b.badge_sheet_id = c.badge_sheet_id WHERE p.kind = 'replacement';
INSERT INTO badge_outbox (id, badge_request_id, desired_status)
SELECT gen_random_uuid(), id, status FROM badge_requests;
INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, after_state)
SELECT gen_random_uuid(), id, 'created', created_by, jsonb_build_object('name', name) FROM badge_requests;

INSERT INTO sheets_outbox
    (id, contest_id, team_id, desired_version, delivered_version, state, attempts, lease_until, last_delivered_projection)
SELECT gen_random_uuid(), t.contest_id, t.id, r.version, r.version - 1,
       CASE WHEN t.number = '011' THEN 'inflight' ELSE 'pending' END, 2,
       CASE WHEN t.number = '011' THEN now() + interval '10 minutes' END,
       CASE WHEN r.version > 1 THEN '{"status":"REGISTRED","comment":"","materials":[["pack","FALSE"]]}'::jsonb END
FROM registrations r JOIN teams t ON t.id = r.team_id;

INSERT INTO client_operations
    (operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload)
SELECT gen_random_uuid(), r.created_by_id, t.contest_id, t.id, 'registration.confirm',
       'legacy', '{"base_version":0}', 'accepted', jsonb_build_object('registration_id', r.id, 'version', 1)
FROM registrations r JOIN teams t ON t.id = r.team_id WHERE t.number = '007';
INSERT INTO registration_audit (id, registration_id, operation_id, actor_installation_id, action, after_state)
SELECT gen_random_uuid(), r.id, o.operation_id, o.installation_id, o.kind,
       '{"version":1,"free_comment":"superseded"}'
FROM client_operations o JOIN registrations r ON r.team_id = o.team_id;
