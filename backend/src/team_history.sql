-- $1 scopes every source to a contest. $2 is present only on the admin card.
-- Return compact event metadata to phones, never raw snapshots or requests.
WITH scope AS (
    SELECT t.id, r.id AS registration_id
    FROM teams t LEFT JOIN registrations r ON r.team_id = t.id
    WHERE t.contest_id = $1 AND ($2::uuid IS NULL OR t.id = $2)
), history AS (
    SELECT e.team_id, e.id::text, e.sequence, e.kind,
           CASE WHEN e.time_source = 'migration' THEN 'migration'
                WHEN jsonb_array_length(e.payload->'warnings') > 0 THEN 'exception'
                ELSE 'action' END AS source,
           e.payload->>'operation_kind' AS operation_kind,
           e.actor_kind, e.actor_id, e.occurred_at, e.received_at, e.time_source,
           e.payload->>'reason' AS reason, NULL::text AS outcome,
           a.before_state, a.after_state, e.payload->'warnings' AS warnings,
           (e.payload->>'disqualification_id')::uuid AS disqualification_id, NULL::uuid AS conflict_id
    FROM scope t JOIN team_events e ON e.team_id = t.id AND e.contest_id = $1
    LEFT JOIN registration_audit a ON $2 IS NOT NULL AND a.operation_id = e.operation_id
    UNION ALL
    SELECT t.id, a.id::text, NULL, a.action, 'legacy', NULL,
           CASE WHEN a.actor_admin_id IS NULL THEN 'registrar' ELSE 'admin' END,
           COALESCE(a.actor_installation_id, a.actor_admin_id),
           a.created_at, a.created_at, 'server', NULL, NULL, a.before_state, a.after_state, NULL, NULL, NULL
    FROM scope t JOIN registration_audit a ON a.registration_id = t.registration_id
    WHERE NOT EXISTS (SELECT 1 FROM team_events e WHERE e.operation_id = a.operation_id)
    UNION ALL
    SELECT t.id, o.operation_id::text, NULL, o.kind, 'service', NULL,
           CASE WHEN o.actor_admin_id IS NULL THEN 'registrar' ELSE 'admin' END,
           COALESCE(o.installation_id, o.actor_admin_id), o.created_at, o.created_at,
           'server', o.response_payload->>'reason', o.outcome,
           o.request_payload->'before_snapshot', o.response_payload, NULL, NULL, sc.id
    FROM scope t JOIN client_operations o ON o.team_id = t.id AND o.contest_id = $1
    LEFT JOIN sync_conflicts sc ON o.outcome = 'conflict' AND sc.operation_id = o.operation_id
        AND sc.contest_id = o.contest_id AND sc.team_id = o.team_id
    WHERE o.outcome IN ('conflict', 'rejected')
    UNION ALL
    SELECT t.id, 'feed-' || c.position, NULL, c.event_kind, 'service', NULL,
           'system', NULL, c.created_at, c.created_at, 'server', NULL, c.outcome, NULL, NULL, NULL, NULL, NULL
    FROM scope t JOIN change_events c ON c.team_id = t.id AND c.contest_id = $1
    WHERE c.event_kind = 'sheets.delivery'
    UNION ALL
    SELECT t.id, a.id::text, NULL, 'badge.' || a.action, 'service', NULL,
           CASE WHEN a.actor_installation_id IS NOT NULL THEN 'registrar'
                WHEN a.actor_admin_id IS NOT NULL THEN 'admin' ELSE 'system' END,
           COALESCE(a.actor_installation_id, a.actor_admin_id),
           a.created_at, a.created_at, 'server', NULL, NULL, a.before_state, a.after_state, NULL, NULL, NULL
    FROM scope t JOIN participant_changes p ON p.registration_id = t.registration_id
    JOIN badge_requests b ON b.participant_change_id = p.id AND b.contest_id = $1
    JOIN badge_request_audit a ON a.badge_request_id = b.id
    UNION ALL
    -- Applying a manual correction already has its own registration operation.
    SELECT t.id, x.id::text, NULL, x.resolution_action, 'service', NULL,
           'admin', x.resolved_by_admin_id, x.resolved_at, x.resolved_at,
           'server', NULL, NULL, x.observed_projection, x.resolution_sheet_projection, NULL, NULL, NULL
    FROM scope t JOIN sheets_outbox o ON o.team_id = t.id AND o.contest_id = $1
    JOIN sheets_conflicts x ON x.outbox_id = o.id
    WHERE x.resolved_at IS NOT NULL AND x.resolution_action = 'keep_postgresql'
)
SELECT h.team_id, h.id, h.sequence, h.kind, h.source, h.operation_kind, h.actor_kind, h.actor_id,
       COALESCE(i.display_name || '#' || i.public_code, 'admin:' || a.username,
                CASE WHEN h.actor_kind = 'system' THEN 'System' END, h.actor_id::text, 'Unknown actor') AS actor_name,
       floor(extract(epoch FROM h.occurred_at) * 1000)::bigint AS occurred_at_ms,
       floor(extract(epoch FROM h.received_at) * 1000)::bigint AS received_at_ms,
       h.time_source, h.reason, h.outcome, h.conflict_id,
       ARRAY(SELECT jsonb_array_elements_text(h.warnings)) AS warnings,
       h.disqualification_id, COALESCE(h.warnings ? 'late', false) AS late,
       CASE WHEN $2 IS NOT NULL THEN h.before_state END AS before_state,
       CASE WHEN $2 IS NOT NULL THEN h.after_state END AS after_state
FROM history h
LEFT JOIN registrar_installations i ON h.actor_kind = 'registrar' AND i.id = h.actor_id
LEFT JOIN admin_accounts a ON h.actor_kind = 'admin' AND a.id = h.actor_id
-- Incomplete legacy audit, ordered journal, then separate operational history.
ORDER BY h.team_id, CASE h.source WHEN 'legacy' THEN 0 WHEN 'service' THEN 2 ELSE 1 END,
         h.sequence, h.received_at, h.id
