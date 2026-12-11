use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::admin_auth::{self, AuthState};

#[derive(Serialize)]
struct ContestStats {
    id: Uuid,
    name: String,
    total_teams: i64,
    registered_teams: i64,
    registered_with_comment: i64,
    unregistered_teams: i64,
    admitted_teams: i64,
    registered_not_admitted: i64,
    admitted_not_registered: i64,
    disqualified_teams: i64,
    teams_with_violation: i64,
    pending: i64,
    inflight: i64,
    blocked: i64,
    undelivered: i64,
    unresolved_conflicts: i64,
    last_successful_delivery_ms: Option<i64>,
    checkin_bound: bool,
    checkin_spreadsheet_id: Option<String>,
    checkin_sheet_gid: Option<i64>,
    badges_bound: bool,
    all_backend_changes_delivered: bool,
}

#[derive(Serialize)]
struct QueueItem {
    id: Uuid,
    contest_id: Uuid,
    contest_name: String,
    team_id: Uuid,
    team_number: String,
    state: String,
    desired_version: i64,
    delivered_version: i64,
    attempts: i32,
    error_summary: Option<&'static str>,
    created_at_ms: i64,
}

#[derive(Serialize)]
struct BadgeQueueItem {
    id: Uuid,
    request_id: Uuid,
    category: String,
    state: String,
    desired_status: String,
    desired_version: i64,
    delivered_version: i64,
    attempts: i32,
    error_summary: Option<&'static str>,
    created_at_ms: i64,
}

#[derive(Serialize)]
struct ConflictItem {
    id: Uuid,
    contest_id: Uuid,
    team_number: String,
    kind: String,
    previous_projection: Option<serde_json::Value>,
    observed_projection: serde_json::Value,
    desired_projection: serde_json::Value,
    created_at_ms: i64,
}

#[derive(Serialize)]
struct AuditItem {
    id: Uuid,
    source: String,
    action: String,
    actor_id: Option<Uuid>,
    actor_name: String,
    contest_id: Option<Uuid>,
    team_number: Option<String>,
    before_state: Option<serde_json::Value>,
    after_state: Option<serde_json::Value>,
    details_state: Option<serde_json::Value>,
    created_at_ms: i64,
}

#[derive(Serialize)]
struct RegistrarItem {
    id: Uuid,
    display_name: String,
    revoked: bool,
    contest_grants: i64,
    badge_role: Option<String>,
    last_seen_at_ms: i64,
}

#[derive(Serialize)]
struct IntegrationStatus {
    checkin_credentials_configured: bool,
    checkin_last_successful_delivery_ms: Option<i64>,
    // Retained API field: means the BADGES worker has local configuration,
    // not that Google is reachable. Last delivery is separate evidence.
    badges_delivery_available: bool,
    badges_last_successful_delivery_ms: Option<i64>,
    badges_pending: i64,
    badges_inflight: i64,
    badges_blocked: i64,
    badges_undelivered: i64,
    oldest_outbox_age_seconds: Option<i64>,
    intake_queued: i64,
    intake_oldest_queued_age_seconds: Option<i64>,
    sheets_pacing: crate::sheets_pacing::Diagnostics,
}

#[derive(Serialize)]
struct Dashboard {
    contests: Vec<ContestStats>,
    queue: Vec<QueueItem>,
    badge_queue: Vec<BadgeQueueItem>,
    unresolved_conflicts: Vec<ConflictItem>,
    audit: Vec<AuditItem>,
    registrars: Vec<RegistrarItem>,
    integration: IntegrationStatus,
}

#[derive(Deserialize)]
struct DashboardQuery {
    contest_id: Option<Uuid>,
    global_only: Option<bool>,
}

#[derive(Deserialize)]
struct AuditQuery {
    contest_id: Uuid,
    team_id: Option<Uuid>,
    before_ms: Option<i64>,
    before_id: Option<Uuid>,
}

#[derive(Serialize)]
struct AuditCursor {
    before_ms: i64,
    before_id: Uuid,
}

#[derive(Serialize)]
struct AuditPage {
    events: Vec<AuditItem>,
    next_cursor: Option<AuditCursor>,
}

const AUDIT_EVENTS_SQL: &str = "SELECT id, source, action, actor_id, actor_name, contest_id, team_number, before_state, after_state, details_state, created_at_ms \
     FROM ( \
       SELECT a.id, 'registration'::text AS source, a.action, COALESCE(a.actor_installation_id, a.actor_admin_id) AS actor_id, \
         COALESCE(i.display_name || '#' || i.public_code, 'admin:' || ad.username, 'Unknown actor') AS actor_name, t.contest_id, t.id AS team_id, t.number::text AS team_number, \
         a.before_state, a.after_state, NULL::jsonb AS details_state, (extract(epoch from a.created_at)*1000)::bigint AS created_at_ms \
         FROM registration_audit a JOIN registrations r ON r.id = a.registration_id \
         JOIN teams t ON t.id = r.team_id LEFT JOIN registrar_installations i ON i.id = a.actor_installation_id \
         LEFT JOIN admin_accounts ad ON ad.id = a.actor_admin_id \
       UNION ALL \
       SELECT o.operation_id, 'operation_attempt', o.kind || ' (' || o.outcome || ')', \
         COALESCE(o.installation_id, o.actor_admin_id), \
         COALESCE(i.display_name || '#' || i.public_code, 'admin:' || ad.username, 'Unknown actor'), \
         o.contest_id, t.id, t.number::text, o.request_payload->'before_snapshot', NULL::jsonb, \
         jsonb_build_object('request', o.request_payload, 'result', o.response_payload), \
         (extract(epoch from o.created_at)*1000)::bigint \
         FROM client_operations o JOIN teams t ON t.id = o.team_id \
         LEFT JOIN registrar_installations i ON i.id = o.installation_id \
         LEFT JOIN admin_accounts ad ON ad.id = o.actor_admin_id \
         WHERE o.outcome IN ('conflict', 'rejected') \
       UNION ALL \
       SELECT a.id, 'contest_config', a.action, a.actor_id, ad.username, a.contest_id, NULL::uuid, NULL::text, \
         a.before_json, a.after_json, NULL::jsonb, (extract(epoch from a.created_at)*1000)::bigint \
         FROM contest_config_audit a JOIN admin_accounts ad ON ad.id = a.actor_id \
       UNION ALL \
       SELECT a.id, 'badge_request', a.action, COALESCE(a.actor_installation_id, a.actor_admin_id), \
         COALESCE(i.display_name || '#' || i.public_code, ad.username, \
                  CASE WHEN a.action = 'sheet_observed' THEN 'sheets' WHEN a.action = 'historical_import' THEN 'initial' END, 'Unknown actor'), \
         r.contest_id, rr.team_id, r.number, a.before_state, a.after_state, NULL::jsonb, (extract(epoch from a.created_at)*1000)::bigint \
         FROM badge_request_audit a JOIN badge_requests r ON r.id = a.badge_request_id \
         LEFT JOIN participant_changes pc ON pc.id = r.participant_change_id \
         LEFT JOIN registrations rr ON rr.id = pc.registration_id \
         LEFT JOIN registrar_installations i ON i.id = a.actor_installation_id \
         LEFT JOIN admin_accounts ad ON ad.id = a.actor_admin_id \
       UNION ALL \
       SELECT a.id, 'access', a.action, a.admin_id, ad.username, \
         CASE WHEN a.resource_kind = 'contest' THEN a.resource_id ELSE NULL END, NULL::uuid, NULL::text, \
         NULL::jsonb, a.details, NULL::jsonb, (extract(epoch from a.created_at)*1000)::bigint \
         FROM installation_access_audit a JOIN admin_accounts ad ON ad.id = a.admin_id \
       UNION ALL \
       SELECT a.id, 'admin_account', a.action, a.actor_id, COALESCE(ad.username, 'System'), \
         NULL::uuid, NULL::uuid, NULL::text, NULL::jsonb, jsonb_build_object('target_id', a.target_id, 'target_username', target.username), NULL::jsonb, \
         (extract(epoch from a.created_at)*1000)::bigint \
         FROM admin_account_audit a LEFT JOIN admin_accounts ad ON ad.id = a.actor_id \
         JOIN admin_accounts target ON target.id = a.target_id \
       UNION ALL \
       SELECT x.id, 'checkin_conflict', x.resolution_action, x.resolved_by_admin_id, ad.username, \
         o.contest_id, t.id, t.number::text, x.observed_projection, \
         jsonb_build_object('previous', x.previous_projection, 'desired', x.desired_projection, \
                            'approved_observed', x.resolution_sheet_projection, 'registration_version', x.resolution_registration_version), NULL::jsonb, \
         (extract(epoch from x.resolved_at)*1000)::bigint \
         FROM sheets_conflicts x JOIN sheets_outbox o ON o.id = x.outbox_id \
         JOIN teams t ON t.id = o.team_id JOIN admin_accounts ad ON ad.id = x.resolved_by_admin_id \
         WHERE x.resolved_at IS NOT NULL \
     ) events WHERE ($1::uuid IS NULL OR contest_id = $1) \
       AND ($2::boolean IS NOT TRUE OR contest_id IS NULL) \
       AND ($3::bigint IS NULL OR (created_at_ms, id) < ($3, $4)) \
       AND ($6::uuid IS NULL OR team_id = $6) \
     ORDER BY created_at_ms DESC, id DESC LIMIT $5";

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/dashboard", get(dashboard))
        .route("/api/admin/audit", get(audit_page))
}

async fn load_audit(
    pool: &sqlx::PgPool,
    contest_id: Option<Uuid>,
    global_only: Option<bool>,
    cursor: Option<AuditCursor>,
    limit: i64,
    team_id: Option<Uuid>,
) -> Result<Vec<AuditItem>, StatusCode> {
    sqlx::query(AUDIT_EVENTS_SQL)
        .bind(contest_id)
        .bind(global_only)
        .bind(cursor.as_ref().map(|value| value.before_ms))
        .bind(cursor.as_ref().map(|value| value.before_id))
        .bind(limit)
        .bind(team_id)
        .fetch_all(pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
        .map(|rows| {
            rows.into_iter()
                .map(|row| AuditItem {
                    id: row.get("id"),
                    source: row.get("source"),
                    action: row.get("action"),
                    actor_id: row.get("actor_id"),
                    actor_name: row.get("actor_name"),
                    contest_id: row.get("contest_id"),
                    team_number: row.get("team_number"),
                    before_state: row.get("before_state"),
                    after_state: row.get("after_state"),
                    details_state: row.get("details_state"),
                    created_at_ms: row.get("created_at_ms"),
                })
                .collect()
        })
}

async fn audit_page(
    State(state): State<AuthState>,
    Query(query): Query<AuditQuery>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<AuditPage>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    if query.before_ms.is_some() != query.before_id.is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let cursor = query
        .before_ms
        .zip(query.before_id)
        .map(|(before_ms, before_id)| AuditCursor {
            before_ms,
            before_id,
        });
    const PAGE_SIZE: usize = 50;
    let mut events = load_audit(
        &state.pool,
        Some(query.contest_id),
        None,
        cursor,
        (PAGE_SIZE + 1) as i64,
        query.team_id,
    )
    .await?;
    let has_more = events.len() > PAGE_SIZE;
    events.truncate(PAGE_SIZE);
    let next_cursor = if has_more {
        events.last().map(|event| AuditCursor {
            before_ms: event.created_at_ms,
            before_id: event.id,
        })
    } else {
        None
    };
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        response_headers,
        Json(AuditPage {
            events,
            next_cursor,
        }),
    ))
}

fn safe_error_summary(error: Option<String>) -> Option<&'static str> {
    let error = error?;
    Some(if error.contains("outside backend") {
        "CHECK-IN output changed outside the backend"
    } else if error.contains("header") {
        "CHECK-IN columns need review"
    } else if error.contains("number") {
        "CHECK-IN team row needs review"
    } else if error.contains("verification") {
        "CHECK-IN write verification failed"
    } else if error.contains("service account") || error.contains("Google token") {
        "Google credentials or token request failed"
    } else {
        "Google Sheets request failed; inspect backend diagnostics"
    })
}

fn safe_badge_error_summary(error: Option<String>) -> Option<&'static str> {
    let error = error?;
    Some(if error.contains("Status changed") {
        "BADGES Status changed in Sheets; review the request"
    } else if error.contains("header") || error.contains("column") {
        "BADGES columns need review"
    } else if error.contains("Request ID") || error.contains("row") {
        "BADGES request row needs review"
    } else if error.contains("service account") || error.contains("Google token") {
        "Google credentials or token request failed"
    } else {
        "Google Sheets request failed; inspect backend diagnostics"
    })
}

async fn dashboard(
    State(state): State<AuthState>,
    Query(query): Query<DashboardQuery>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<Dashboard>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let pool = &state.pool;
    let mut contests = Vec::new();
    for row in sqlx::query(
        "SELECT c.id, c.name, c.badge_sheet_id IS NOT NULL AS badges_bound, \
         cb.spreadsheet_id AS checkin_spreadsheet_id, cb.sheet_gid AS checkin_sheet_gid, \
         cb.contest_id IS NOT NULL AS checkin_bound, \
         counts.*, \
         (SELECT count(*) FROM sheets_outbox o WHERE o.contest_id = c.id AND o.state = 'pending') AS pending, \
         (SELECT count(*) FROM sheets_outbox o WHERE o.contest_id = c.id AND o.state = 'inflight') AS inflight, \
         (SELECT count(*) FROM sheets_outbox o WHERE o.contest_id = c.id AND o.state = 'blocked') AS blocked, \
         (SELECT count(*) FROM sheets_outbox o WHERE o.contest_id = c.id AND (o.state <> 'delivered' OR o.delivered_version < o.desired_version)) AS undelivered, \
         ((SELECT count(*) FROM sheets_conflicts x JOIN sheets_outbox o ON o.id = x.outbox_id WHERE o.contest_id = c.id AND x.resolved_at IS NULL) + \
          (SELECT count(*) FROM sync_conflicts x WHERE x.contest_id = c.id AND x.resolved_at IS NULL)) AS unresolved_conflicts, \
         (SELECT (extract(epoch from max(o.last_delivered_at))*1000)::bigint FROM sheets_outbox o WHERE o.contest_id = c.id) AS last_successful_delivery_ms \
         FROM contests c LEFT JOIN checkin_bindings cb ON cb.contest_id = c.id
         CROSS JOIN LATERAL (
           SELECT count(*) AS total_teams,
                  count(r.id) AS registered_teams,
                  count(*) FILTER (WHERE r.id IS NULL) AS unregistered_teams,
                  count(r.id) FILTER (WHERE btrim(r.free_comment) <> '' OR EXISTS (
                    SELECT 1 FROM participant_changes p WHERE p.registration_id = r.id AND p.active
                  )) AS registered_with_comment,
                  count(s.admission_id) AS admitted_teams,
                  count(r.id) FILTER (WHERE s.admission_id IS NULL) AS registered_not_admitted,
                  count(s.admission_id) FILTER (WHERE r.id IS NULL) AS admitted_not_registered,
                  count(s.disqualification_id) AS disqualified_teams,
                  count(*) FILTER (WHERE s.has_violation) AS teams_with_violation
           FROM team_action_state s LEFT JOIN registrations r ON r.team_id = s.team_id
           WHERE s.contest_id = c.id
         ) counts
         WHERE $1::uuid IS NULL OR c.id = $1 ORDER BY c.name, c.id",
    )
    .bind(query.contest_id)
    .fetch_all(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        let pending: i64 = row.get("pending");
        let inflight: i64 = row.get("inflight");
        let blocked: i64 = row.get("blocked");
        let undelivered: i64 = row.get("undelivered");
        let unresolved_conflicts: i64 = row.get("unresolved_conflicts");
        contests.push(ContestStats {
            id: row.get("id"), name: row.get("name"), total_teams: row.get("total_teams"),
            registered_teams: row.get("registered_teams"), registered_with_comment: row.get("registered_with_comment"),
            unregistered_teams: row.get("unregistered_teams"),
            admitted_teams: row.get("admitted_teams"),
            registered_not_admitted: row.get("registered_not_admitted"),
            admitted_not_registered: row.get("admitted_not_registered"),
            disqualified_teams: row.get("disqualified_teams"),
            teams_with_violation: row.get("teams_with_violation"),
            pending, inflight, blocked, undelivered, unresolved_conflicts,
            last_successful_delivery_ms: row.get("last_successful_delivery_ms"),
            checkin_bound: row.get("checkin_bound"),
            checkin_spreadsheet_id: row.get("checkin_spreadsheet_id"),
            checkin_sheet_gid: row.get("checkin_sheet_gid"),
            badges_bound: row.get("badges_bound"),
            all_backend_changes_delivered: undelivered == 0 && unresolved_conflicts == 0,
        });
    }

    let mut queue = Vec::new();
    for row in sqlx::query(
        "SELECT o.id, o.contest_id, c.name AS contest_name, o.team_id, t.number AS team_number, \
         o.state, o.desired_version, o.delivered_version, o.attempts, o.last_error, \
         (extract(epoch from o.created_at)*1000)::bigint AS created_at_ms \
         FROM sheets_outbox o JOIN contests c ON c.id = o.contest_id JOIN teams t ON t.id = o.team_id \
         WHERE o.state <> 'delivered' OR o.delivered_version < o.desired_version \
         ORDER BY o.created_at, o.id",
    )
    .fetch_all(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        queue.push(QueueItem { id: row.get("id"), contest_id: row.get("contest_id"), contest_name: row.get("contest_name"),
            team_id: row.get("team_id"), team_number: row.get("team_number"), state: row.get("state"),
            desired_version: row.get("desired_version"), delivered_version: row.get("delivered_version"),
            attempts: row.get("attempts"), error_summary: safe_error_summary(row.get("last_error")), created_at_ms: row.get("created_at_ms") });
    }

    let mut badge_queue = Vec::new();
    for row in sqlx::query(
        "SELECT o.id, o.badge_request_id AS request_id, c.name AS category, o.state, o.desired_status, \
         o.desired_version, o.delivered_version, o.attempts, o.last_error, \
         (extract(epoch from o.created_at)*1000)::bigint AS created_at_ms \
         FROM badge_outbox o JOIN badge_requests r ON r.id = o.badge_request_id \
         JOIN badge_categories c ON c.id = r.category_id \
         WHERE o.state <> 'delivered' OR o.delivered_version < o.desired_version \
         ORDER BY o.created_at, o.id",
    )
    .fetch_all(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        badge_queue.push(BadgeQueueItem {
            id: row.get("id"), request_id: row.get("request_id"), category: row.get("category"),
            state: row.get("state"), desired_status: row.get("desired_status"),
            desired_version: row.get("desired_version"), delivered_version: row.get("delivered_version"),
            attempts: row.get("attempts"), error_summary: safe_badge_error_summary(row.get("last_error")),
            created_at_ms: row.get("created_at_ms"),
        });
    }

    let mut unresolved = Vec::new();
    for row in sqlx::query(
        "SELECT x.id, o.contest_id, t.number AS team_number, x.kind, x.previous_projection, \
         x.observed_projection, x.desired_projection, (extract(epoch from x.created_at)*1000)::bigint AS created_at_ms \
         FROM sheets_conflicts x JOIN sheets_outbox o ON o.id = x.outbox_id JOIN teams t ON t.id = o.team_id \
         WHERE x.resolved_at IS NULL ORDER BY x.created_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        unresolved.push(ConflictItem { id: row.get("id"), contest_id: row.get("contest_id"),
            team_number: row.get("team_number"), kind: row.get("kind"),
            previous_projection: row.get("previous_projection"), observed_projection: row.get("observed_projection"),
            desired_projection: row.get("desired_projection"), created_at_ms: row.get("created_at_ms") });
    }

    let audit = load_audit(pool, query.contest_id, query.global_only, None, 100, None).await?;

    let mut registrars = Vec::new();
    for row in sqlx::query(
        "SELECT i.id, i.display_name || '#' || i.public_code AS display_name, i.revoked_at IS NOT NULL AS revoked, \
         (extract(epoch from i.last_seen_at)*1000)::bigint AS last_seen_at_ms, \
         (SELECT count(*) FROM contest_access_grants g WHERE g.installation_id = i.id AND g.revoked_at IS NULL) AS contest_grants, \
         (SELECT max(g.role) FROM badge_access_grants g WHERE g.installation_id = i.id AND g.revoked_at IS NULL) AS badge_role \
         FROM registrar_installations i ORDER BY i.last_seen_at DESC",
    )
    .fetch_all(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        registrars.push(RegistrarItem { id: row.get("id"), display_name: row.get("display_name"), revoked: row.get("revoked"),
            contest_grants: row.get("contest_grants"), badge_role: row.get("badge_role"), last_seen_at_ms: row.get("last_seen_at_ms") });
    }

    let checkin_last_successful_delivery_ms = contests
        .iter()
        .filter_map(|contest| contest.last_successful_delivery_ms)
        .max();
    let oldest_outbox_age_seconds: Option<i64> = sqlx::query_scalar(
        "SELECT (extract(epoch from (now() - min(created_at))))::bigint FROM (\
         SELECT created_at FROM sheets_outbox WHERE state <> 'delivered' OR delivered_version < desired_version \
         UNION ALL SELECT created_at FROM badge_outbox WHERE state <> 'delivered' OR delivered_version < desired_version) outstanding",
    )
    .fetch_one(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let badge_metrics = sqlx::query(
        "SELECT count(*) FILTER (WHERE state = 'pending') AS pending, \
         count(*) FILTER (WHERE state = 'inflight') AS inflight, \
         count(*) FILTER (WHERE state = 'blocked') AS blocked, \
         count(*) FILTER (WHERE state <> 'delivered' OR delivered_version < desired_version) AS undelivered, \
         (extract(epoch from max(last_delivered_at))*1000)::bigint AS last_successful_delivery_ms \
         FROM badge_outbox",
    )
    .fetch_one(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let intake_metrics = sqlx::query(
        "SELECT count(*) AS queued, \
         (extract(epoch from (now() - min(created_at))))::bigint AS oldest_queued_age_seconds \
         FROM operation_intake WHERE state = 'queued'",
    )
    .fetch_one(pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let integration = IntegrationStatus {
        checkin_credentials_configured: (state.config.checkin_test_id.is_some()
            || state.config.allow_unlisted_spreadsheets)
            && state
                .config
                .service_account_file
                .as_ref()
                .is_some_and(|path| std::path::Path::new(path).is_file()),
        checkin_last_successful_delivery_ms,
        badges_delivery_available: (state.config.badges_test_id.is_some()
            || state.config.allow_unlisted_spreadsheets)
            && state
                .config
                .service_account_file
                .as_ref()
                .is_some_and(|path| std::path::Path::new(path).is_file()),
        badges_last_successful_delivery_ms: badge_metrics.get("last_successful_delivery_ms"),
        badges_pending: badge_metrics.get("pending"),
        badges_inflight: badge_metrics.get("inflight"),
        badges_blocked: badge_metrics.get("blocked"),
        badges_undelivered: badge_metrics.get("undelivered"),
        oldest_outbox_age_seconds,
        intake_queued: intake_metrics.get("queued"),
        intake_oldest_queued_age_seconds: intake_metrics.get("oldest_queued_age_seconds"),
        sheets_pacing: crate::sheets_pacing::diagnostics(),
    };
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        response_headers,
        Json(Dashboard {
            contests,
            queue,
            badge_queue,
            unresolved_conflicts: unresolved,
            audit,
            registrars,
            integration,
        }),
    ))
}
