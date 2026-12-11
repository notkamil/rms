use std::collections::HashSet;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    change_feed,
    checkin_outbox::{self, CheckinProjection},
    registration::RegistrationResult,
    registration_conflicts,
};

#[derive(Clone, Debug, Serialize)]
pub struct ManualConversionPreview {
    pub free_comment: String,
    pub received_materials: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckinConflictDetail {
    pub id: Uuid,
    pub contest_id: Uuid,
    pub team_id: Uuid,
    pub team_number: String,
    pub created_at: String,
    pub registration_version: i64,
    pub desired_version: i64,
    pub delivered_version: i64,
    pub previous_projection: Option<CheckinProjection>,
    pub observed_projection: CheckinProjection,
    pub desired_projection: CheckinProjection,
    pub can_apply_manual: bool,
    pub manual_block_reason: Option<String>,
    pub manual_conversion_preview: Option<ManualConversionPreview>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ResolveRequest {
    pub resolution: String,
    pub expected_registration_version: i64,
    pub expected_desired_version: i64,
    pub expected_observed_projection: CheckinProjection,
}

#[derive(Debug, Serialize)]
pub struct ResolveResult {
    pub outcome: &'static str,
    pub resolution: String,
    pub registration_version: i64,
    pub desired_version: i64,
}

#[derive(Debug, Serialize)]
pub struct ResolveError {
    pub reason: String,
}

type ApiError = (StatusCode, Json<ResolveError>);

fn api_error(status: StatusCode, reason: impl Into<String>) -> ApiError {
    (
        status,
        Json(ResolveError {
            reason: reason.into(),
        }),
    )
}

fn decode_projection(value: serde_json::Value) -> Result<CheckinProjection, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}

fn decode_optional_projection(
    value: Option<serde_json::Value>,
) -> Result<Option<CheckinProjection>, String> {
    value.map(decode_projection).transpose()
}

fn manual_preview(
    previous: Option<&CheckinProjection>,
    observed: &CheckinProjection,
    desired: &CheckinProjection,
    current_free_comment: &str,
    has_participant_changes: bool,
    enabled_materials: &HashSet<String>,
) -> Result<ManualConversionPreview, &'static str> {
    let Some(previous) = previous else {
        return Err("No confirmed CHECK-IN baseline; use the registration editor");
    };
    if observed.metadata != previous.metadata {
        return Err("Last updated or By whom changed; use the registration editor");
    }
    let free_comment = if observed.comment == desired.comment {
        current_free_comment.to_owned()
    } else if has_participant_changes {
        return Err("Comment contains participant details; use the registration editor");
    } else {
        observed.comment.trim().to_owned()
    };
    let expected_status = if has_participant_changes || !free_comment.is_empty() {
        "REG WITH COMM"
    } else {
        "REGISTRED"
    };
    if observed.status != expected_status {
        return Err(
            "Status cannot be converted into registration fields; use the registration editor",
        );
    }
    if observed.materials.len() != desired.materials.len() {
        return Err("Material columns changed; review CHECK-IN configuration");
    }
    let mut received = Vec::new();
    for ((observed_key, observed_value), (desired_key, _)) in
        observed.materials.iter().zip(&desired.materials)
    {
        if observed_key != desired_key || !enabled_materials.contains(observed_key) {
            return Err("Material columns changed or are disabled; use the registration editor");
        }
        match observed_value.as_str() {
            "TRUE" => received.push(observed_key.clone()),
            "FALSE" => {}
            _ => return Err("Material value is not a checkbox value; use the registration editor"),
        }
    }
    if observed.comment == desired.comment && observed.materials == desired.materials {
        return Err("No registration field differs; use Keep PostgreSQL instead");
    }
    Ok(ManualConversionPreview {
        free_comment,
        received_materials: received,
    })
}

pub async fn detail(pool: &PgPool, id: Uuid) -> Result<Option<CheckinConflictDetail>, String> {
    let row = sqlx::query("SELECT x.id, x.previous_projection, x.observed_projection, to_char(x.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, o.id AS outbox_id, o.contest_id, o.team_id, o.desired_version, o.delivered_version, t.number::text AS team_number, r.version AS registration_version, r.free_comment, EXISTS(SELECT 1 FROM participant_changes p WHERE p.registration_id = r.id AND p.active) AS has_participant_changes FROM sheets_conflicts x JOIN sheets_outbox o ON o.id = x.outbox_id JOIN teams t ON t.id = o.team_id JOIN registrations r ON r.team_id = o.team_id WHERE x.id = $1 AND x.resolved_at IS NULL")
        .bind(id).fetch_optional(pool).await.map_err(|e| e.to_string())?;
    let Some(row) = row else {
        return Ok(None);
    };
    let outbox_id: Uuid = row.get("outbox_id");
    let desired = checkin_outbox::current_projection(pool, outbox_id).await?;
    let previous = decode_optional_projection(row.get("previous_projection"))?;
    let observed = decode_projection(row.get("observed_projection"))?;
    let enabled: HashSet<String> =
        sqlx::query_scalar("SELECT key FROM material_types WHERE contest_id = $1 AND is_enabled")
            .bind(row.get::<Uuid, _>("contest_id"))
            .fetch_all(pool)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
    let conversion = manual_preview(
        previous.as_ref(),
        &observed,
        &desired,
        row.get::<String, _>("free_comment").as_str(),
        row.get("has_participant_changes"),
        &enabled,
    );
    let (manual_conversion_preview, manual_block_reason) = match conversion {
        Ok(preview) => (Some(preview), None),
        Err(reason) => (None, Some(reason.to_owned())),
    };
    Ok(Some(CheckinConflictDetail {
        id: row.get("id"),
        contest_id: row.get("contest_id"),
        team_id: row.get("team_id"),
        team_number: row.get("team_number"),
        created_at: row.get("created_at"),
        registration_version: row.get("registration_version"),
        desired_version: row.get("desired_version"),
        delivered_version: row.get("delivered_version"),
        previous_projection: previous,
        observed_projection: observed,
        desired_projection: desired,
        can_apply_manual: manual_conversion_preview.is_some(),
        manual_block_reason,
        manual_conversion_preview,
    }))
}

pub async fn unresolved(pool: &PgPool) -> Result<Vec<CheckinConflictDetail>, String> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM sheets_conflicts WHERE resolved_at IS NULL ORDER BY created_at DESC, id",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut details = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(detail) = detail(pool, id).await? {
            details.push(detail);
        }
    }
    Ok(details)
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/checkin-conflicts", get(list_handler))
        .route("/api/admin/checkin-conflicts/{id}", get(detail_handler))
        .route(
            "/api/admin/checkin-conflicts/{id}/resolve",
            axum::routing::post(resolve_handler),
        )
}

async fn list_handler(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Vec<CheckinConflictDetail>>, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    unresolved(&state.pool)
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn detail_handler(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<CheckinConflictDetail>, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    detail(&state.pool, id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn resolve_handler(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<ResolveRequest>,
) -> Result<Json<ResolveResult>, ApiError> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(|status| api_error(status, "admin_auth_required"))?;
    let detail = match detail(&state.pool, id)
        .await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "detail_unavailable"))?
    {
        Some(detail) => detail,
        None => {
            let exists: Option<bool> = sqlx::query_scalar(
                "SELECT resolved_at IS NOT NULL FROM sheets_conflicts WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
            return Err(match exists {
                Some(true) => api_error(StatusCode::CONFLICT, "conflict_already_resolved"),
                _ => api_error(StatusCode::NOT_FOUND, "conflict_not_found"),
            });
        }
    };
    let credential = state
        .config
        .service_account_file
        .as_deref()
        .ok_or_else(|| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "checkin_credentials_unavailable",
            )
        })?;
    let outbox_id: Uuid =
        sqlx::query_scalar("SELECT outbox_id FROM sheets_conflicts WHERE id = $1")
            .bind(id)
            .fetch_one(&state.pool)
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "outbox_unavailable"))?;
    let spreadsheet_id: String = sqlx::query_scalar("SELECT b.spreadsheet_id FROM sheets_outbox o JOIN checkin_bindings b ON b.contest_id = o.contest_id WHERE o.id = $1")
        .bind(outbox_id).fetch_one(&state.pool).await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "binding_unavailable"))?;
    let allowed = if state.config.allow_unlisted_spreadsheets {
        spreadsheet_id.as_str()
    } else {
        state.config.checkin_test_id.as_deref().ok_or_else(|| {
            api_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "checkin_credentials_unavailable",
            )
        })?
    };
    let observed = checkin_outbox::read_observed(&state.pool, outbox_id, allowed, credential)
        .await
        .map_err(|_| api_error(StatusCode::SERVICE_UNAVAILABLE, "sheet_read_failed"))?;
    if observed != request.expected_observed_projection || observed != detail.observed_projection {
        return Err(api_error(StatusCode::CONFLICT, "stale_sheet_projection"));
    }
    resolve_with_observed(&state.pool, id, session.admin.id, &request, &observed)
        .await
        .map(Json)
}

pub async fn resolve_with_observed(
    pool: &PgPool,
    id: Uuid,
    admin_id: Uuid,
    request: &ResolveRequest,
    observed: &CheckinProjection,
) -> Result<ResolveResult, ApiError> {
    if !matches!(
        request.resolution.as_str(),
        "keep_postgresql" | "apply_manual"
    ) {
        return Err(api_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_resolution",
        ));
    }
    if observed != &request.expected_observed_projection {
        return Err(api_error(StatusCode::CONFLICT, "stale_sheet_projection"));
    }
    let row = sqlx::query("SELECT o.team_id, o.contest_id, o.id AS outbox_id FROM sheets_conflicts x JOIN sheets_outbox o ON o.id = x.outbox_id WHERE x.id = $1")
        .bind(id).fetch_optional(pool).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?.ok_or_else(|| api_error(StatusCode::NOT_FOUND, "conflict_not_found"))?;
    let team_id: Uuid = row.get("team_id");
    let contest_id: Uuid = row.get("contest_id");
    let outbox_id: Uuid = row.get("outbox_id");
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    let team = sqlx::query("SELECT source_revision FROM teams WHERE id = $1 FOR UPDATE")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    let source_revision: i64 = team.get("source_revision");
    let registration = sqlx::query(
        "SELECT id, version, free_comment FROM registrations WHERE team_id = $1 FOR UPDATE",
    )
    .bind(team_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    let registration_id: Uuid = registration.get("id");
    let version: i64 = registration.get("version");
    let outbox = sqlx::query("SELECT desired_version, state, conflict_id, last_delivered_projection FROM sheets_outbox WHERE id = $1 FOR UPDATE")
        .bind(outbox_id).fetch_one(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    let conflict = sqlx::query("SELECT resolved_at IS NOT NULL AS resolved, previous_projection, observed_projection FROM sheets_conflicts WHERE id = $1 FOR UPDATE")
        .bind(id).fetch_one(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    if conflict.get::<bool, _>("resolved")
        || outbox.get::<Option<Uuid>, _>("conflict_id") != Some(id)
        || outbox.get::<String, _>("state") != "blocked"
    {
        return Err(api_error(StatusCode::CONFLICT, "conflict_already_resolved"));
    }
    if version != request.expected_registration_version {
        return Err(api_error(
            StatusCode::CONFLICT,
            "stale_registration_version",
        ));
    }
    let desired_version: i64 = outbox.get("desired_version");
    if desired_version != request.expected_desired_version {
        return Err(api_error(StatusCode::CONFLICT, "stale_desired_version"));
    }
    if desired_version != version {
        return Err(api_error(StatusCode::CONFLICT, "stale_desired_version"));
    }
    let stored_observed = decode_projection(conflict.get("observed_projection")).map_err(|_| {
        api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "invalid_stored_projection",
        )
    })?;
    if stored_observed != *observed {
        return Err(api_error(StatusCode::CONFLICT, "stale_sheet_projection"));
    }
    let previous =
        decode_optional_projection(conflict.get("previous_projection")).map_err(|_| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid_stored_projection",
            )
        })?;
    let confirmed =
        decode_optional_projection(outbox.get("last_delivered_projection")).map_err(|_| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid_stored_projection",
            )
        })?;
    if previous != confirmed {
        return Err(api_error(
            StatusCode::CONFLICT,
            "stale_confirmed_projection",
        ));
    }
    let mut next_version = version;
    if request.resolution == "apply_manual" {
        let current = registration_conflicts::current_snapshot(&mut tx, team_id, source_revision)
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
        let has_changes = !current.participant_changes.is_empty();
        let enabled: HashSet<String> = sqlx::query_scalar(
            "SELECT key FROM material_types WHERE contest_id = $1 AND is_enabled",
        )
        .bind(contest_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?
        .into_iter()
        .collect();
        let desired = checkin_outbox::current_projection(pool, outbox_id)
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "projection_unavailable"))?;
        let preview = manual_preview(
            previous.as_ref(),
            observed,
            &desired,
            &current.free_comment,
            has_changes,
            &enabled,
        )
        .map_err(|_| api_error(StatusCode::UNPROCESSABLE_ENTITY, "manual_conversion_unsafe"))?;
        next_version = version + 1;
        let operation_id = Uuid::new_v4();
        let payload = serde_json::json!({"conflict_id":id,"resolution":"apply_manual","observed_projection":observed});
        let hash = format!("{:x}", Sha256::digest(payload.to_string().as_bytes()));
        sqlx::query("INSERT INTO client_operations (operation_id, installation_id, actor_admin_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,NULL,$2,$3,$4,'sheets.manual_reconcile',$5,$6,'accepted',$7)")
            .bind(operation_id).bind(admin_id).bind(contest_id).bind(team_id).bind(hash).bind(payload)
            .bind(serde_json::json!({"outcome":"accepted","version":next_version}))
            .execute(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
        sqlx::query("UPDATE registrations SET free_comment = $2, version = $3, last_changed_by_kind = 'admin', last_changed_by_id = $4, updated_at = now() WHERE id = $1")
            .bind(registration_id).bind(&preview.free_comment).bind(next_version).bind(admin_id)
            .execute(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
        for (key, value) in &observed.materials {
            let material_id: Uuid = sqlx::query_scalar(
                "SELECT id FROM material_types WHERE contest_id = $1 AND key = $2 AND is_enabled",
            )
            .bind(contest_id)
            .bind(key)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
            sqlx::query("INSERT INTO registration_materials (registration_id, material_type_id, received, updated_by, updated_by_admin_id) VALUES ($1,$2,$3,NULL,$4) ON CONFLICT (registration_id, material_type_id) DO UPDATE SET received = EXCLUDED.received, updated_by = NULL, updated_by_admin_id = EXCLUDED.updated_by_admin_id, updated_at = now()")
                .bind(registration_id).bind(material_id).bind(value == "TRUE").bind(admin_id)
                .execute(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
        }
        let mut after = current.clone();
        after.version = next_version;
        after.free_comment = preview.free_comment;
        after.received_materials = preview.received_materials;
        sqlx::query("INSERT INTO registration_audit (id, registration_id, operation_id, actor_installation_id, actor_admin_id, action, before_state, after_state) VALUES ($1,$2,$3,NULL,$4,'sheets.manual_reconcile',$5,$6)")
            .bind(Uuid::new_v4()).bind(registration_id).bind(operation_id).bind(admin_id)
            .bind(serde_json::to_value(current).map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR,"serialization_error"))?)
            .bind(serde_json::to_value(after).map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR,"serialization_error"))?)
            .execute(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
        crate::team_events::append_registration(&mut tx, operation_id, None, None)
            .await
            .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
        change_feed::append(
            &mut tx,
            contest_id,
            team_id,
            &RegistrationResult {
                operation_id,
                outcome: "accepted".into(),
                registration_id: Some(registration_id),
                version: Some(next_version),
                status: Some(observed.status.clone()),
                current_source_revision: Some(source_revision),
                reason: None,
                conflict_id: None,
            },
        )
        .await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    }
    sqlx::query("UPDATE sheets_conflicts SET resolved_at = now(), resolved_by_admin_id = $2, resolution_action = $3, resolution_registration_version = $4, resolution_sheet_projection = $5 WHERE id = $1")
        .bind(id).bind(admin_id).bind(&request.resolution).bind(next_version)
        .bind(serde_json::to_value(observed).map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR,"serialization_error"))?)
        .execute(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR,"database_error"))?;
    sqlx::query("UPDATE sheets_outbox SET state = 'pending', conflict_id = NULL, approved_observed_projection = $2, desired_version = $3, next_attempt_at = now(), lease_until = NULL, last_error = NULL, updated_at = now() WHERE id = $1")
        .bind(outbox_id)
        .bind(serde_json::to_value(observed).map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR,"serialization_error"))?)
        .bind(next_version)
        .execute(&mut *tx).await.map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR,"database_error"))?;
    tx.commit()
        .await
        .map_err(|_| api_error(StatusCode::INTERNAL_SERVER_ERROR, "database_error"))?;
    Ok(ResolveResult {
        outcome: "accepted",
        resolution: request.resolution.clone(),
        registration_version: next_version,
        desired_version: next_version,
    })
}
