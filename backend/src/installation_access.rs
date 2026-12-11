//! Installation identity and invitation requests. A random 256-bit device secret is
//! used as the bearer credential; it is never included in invitation QR data.
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::{
    admin_auth, change_feed, operation_intake,
    registration::{self, RegistrationResult},
    registration_update::{self, UpdateKind},
    team_store,
};

#[derive(Deserialize)]
struct CreateInstallation {
    installation_id: Uuid,
    display_name: String,
    secret: String,
}

#[derive(Serialize)]
struct Hello {
    service: &'static str,
}

#[derive(Serialize)]
struct InstallationCreated {
    installation_id: Uuid,
    public_code: String,
}

#[derive(Deserialize)]
struct InvitationRequest {
    code: String,
}

#[derive(Serialize)]
struct RequestCreated {
    request_id: Uuid,
    state: &'static str,
}

#[derive(Serialize)]
struct ContestAccess {
    id: Uuid,
    permissions: Vec<String>,
    name: String,
}

#[derive(Serialize)]
struct PendingAccess {
    id: Uuid,
    resource_id: Uuid,
    resource_name: String,
    state: String,
}

#[derive(Serialize)]
struct BadgeAccess {
    id: Uuid,
    role: String,
}

#[derive(Serialize)]
struct InstallationStatus {
    id: Uuid,
    display_name: String,
    public_code: String,
    display_offset_minutes: i32,
    revoked: bool,
    contests: Vec<ContestAccess>,
    contest_requests: Vec<PendingAccess>,
    badges: Vec<BadgeAccess>,
    badge_requests: Vec<PendingAccess>,
}

#[derive(Deserialize)]
struct ChangesQuery {
    after: Option<i64>,
    limit: Option<i64>,
}

#[derive(Serialize)]
struct ContestBootstrap {
    cursor: i64,
    snapshot: team_store::ContestSnapshot,
}

pub fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/api/installations/hello", get(hello))
        .route("/api/installations", post(create_installation))
        .route("/api/installations/me", get(status))
        .route("/api/installations/contest-requests", post(request_contest))
        .route("/api/installations/badge-requests", post(request_badges))
        .route("/api/contests/{contest_id}/snapshot", get(contest_snapshot))
        .route("/api/contests/{contest_id}/changes", get(contest_changes))
        .route(
            "/api/contests/{contest_id}/bootstrap",
            get(contest_bootstrap),
        )
        .route(
            "/api/contests/{contest_id}/operations",
            post(enqueue_operation),
        )
        .route(
            "/api/contests/{contest_id}/operations/batch",
            post(enqueue_operation_batch),
        )
        .route(
            "/api/operations/{operation_id}",
            get(operation_status_by_id),
        )
        .route(
            "/api/contests/{contest_id}/teams/{team_id}/registrations",
            post(confirm_registration),
        )
        .route(
            "/api/contests/{contest_id}/teams/{team_id}/registrations/edit",
            post(edit_registration),
        )
        .route(
            "/api/contests/{contest_id}/teams/{team_id}/registrations/materials/update",
            post(update_materials),
        )
        .route(
            "/api/contests/{contest_id}/teams/{team_id}/registrations/comment",
            post(update_comment),
        )
        .with_state(pool)
}

async fn enqueue_operation(
    State(pool): State<PgPool>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<operation_intake::IntakeRequest>,
) -> Result<(StatusCode, Json<operation_intake::IntakeReceipt>), StatusCode> {
    if authenticate(&pool, &headers).await? != request.installation_id {
        return Err(StatusCode::FORBIDDEN);
    }
    let receipt = operation_intake::enqueue(&pool, contest_id, &request)
        .await
        .map_err(intake_error_status)?;
    let status = if receipt.state == "queued" {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(receipt)))
}

async fn enqueue_operation_batch(
    State(pool): State<PgPool>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<operation_intake::IntakeBatchRequest>,
) -> Result<Json<operation_intake::IntakeBatchReceipt>, StatusCode> {
    let installation_id = authenticate(&pool, &headers).await?;
    if request
        .operations
        .iter()
        .any(|item| item.installation_id != installation_id)
    {
        return Err(StatusCode::FORBIDDEN);
    }
    operation_intake::enqueue_batch(&pool, contest_id, &request.operations)
        .await
        .map(Json)
        .map_err(intake_error_status)
}

async fn operation_status_by_id(
    State(pool): State<PgPool>,
    Path(operation_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<operation_intake::IntakeReceipt>, StatusCode> {
    let installation_id = authenticate(&pool, &headers).await?;
    operation_intake::status(&pool, installation_id, operation_id)
        .await
        .map_err(intake_error_status)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

fn intake_error_status(error: operation_intake::IntakeError) -> StatusCode {
    match error {
        operation_intake::IntakeError::Invalid => StatusCode::BAD_REQUEST,
        operation_intake::IntakeError::Reused => StatusCode::CONFLICT,
        operation_intake::IntakeError::Overloaded => StatusCode::TOO_MANY_REQUESTS,
        operation_intake::IntakeError::Storage(_) => {
            crate::ops_logging::event("error", "operation_intake", "storage_failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

async fn contest_changes(
    State(pool): State<PgPool>,
    Path(contest_id): Path<Uuid>,
    Query(query): Query<ChangesQuery>,
    headers: HeaderMap,
) -> Result<Json<change_feed::ChangePage>, StatusCode> {
    let after = query.after.unwrap_or(0);
    let limit = query.limit.unwrap_or(100);
    if after < 0 || !(1..=100).contains(&limit) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let installation_id = authenticate(&pool, &headers).await?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !has_contest_grant(&mut tx, installation_id, contest_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        return Err(StatusCode::FORBIDDEN);
    }
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    change_feed::page(&pool, contest_id, after, limit)
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn contest_snapshot(
    State(pool): State<PgPool>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<team_store::ContestSnapshot>, StatusCode> {
    let installation_id = authenticate(&pool, &headers).await?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let allowed = has_contest_grant(&mut tx, installation_id, contest_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !allowed {
        return Err(StatusCode::FORBIDDEN);
    }
    let snapshot = team_store::snapshot(&pool, contest_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(snapshot)
}

async fn contest_bootstrap(
    State(pool): State<PgPool>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<ContestBootstrap>, StatusCode> {
    let installation_id = authenticate(&pool, &headers).await?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !has_contest_grant(&mut tx, installation_id, contest_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        return Err(StatusCode::FORBIDDEN);
    }
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // Read the cursor before the snapshot. Later changes are safe to replay.
    let cursor = change_feed::position(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let snapshot = team_store::snapshot(&pool, contest_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(ContestBootstrap { cursor, snapshot }))
}

fn operation_status(result: &RegistrationResult) -> StatusCode {
    match result.outcome.as_str() {
        "accepted" => StatusCode::OK,
        "conflict" => StatusCode::CONFLICT,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    }
}

#[derive(Deserialize)]
pub(crate) struct PhoneCommand<T> {
    #[serde(flatten)]
    pub command: T,
    occurred_at_ms: Option<i64>,
}

impl<T> PhoneCommand<T> {
    pub(crate) fn submission(&self) -> Result<registration::Submission, StatusCode> {
        if self
            .occurred_at_ms
            .is_some_and(|ms| !crate::team_events::valid_occurred_at_ms(ms))
        {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        Ok(registration::Submission {
            occurred_at_ms: self.occurred_at_ms,
            ..Default::default()
        })
    }
}

async fn confirm_registration(
    State(pool): State<PgPool>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<PhoneCommand<registration::ConfirmRegistration>>,
) -> Result<(StatusCode, Json<RegistrationResult>), StatusCode> {
    if Some(authenticate(&pool, &headers).await?) != request.command.installation_id {
        return Err(StatusCode::FORBIDDEN);
    }
    let result = registration::confirm_submission(
        &pool,
        contest_id,
        team_id,
        &request.command,
        true,
        request.submission()?,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((operation_status(&result), Json(result)))
}

async fn edit_registration(
    State(pool): State<PgPool>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<PhoneCommand<registration_update::UpdateRegistration>>,
) -> Result<(StatusCode, Json<RegistrationResult>), StatusCode> {
    authenticated_update(
        pool,
        contest_id,
        team_id,
        headers,
        request,
        UpdateKind::Edit,
    )
    .await
}

async fn update_materials(
    State(pool): State<PgPool>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<PhoneCommand<registration_update::UpdateRegistration>>,
) -> Result<(StatusCode, Json<RegistrationResult>), StatusCode> {
    authenticated_update(
        pool,
        contest_id,
        team_id,
        headers,
        request,
        UpdateKind::SetMaterials,
    )
    .await
}

async fn update_comment(
    State(pool): State<PgPool>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<PhoneCommand<registration_update::UpdateRegistration>>,
) -> Result<(StatusCode, Json<RegistrationResult>), StatusCode> {
    authenticated_update(
        pool,
        contest_id,
        team_id,
        headers,
        request,
        UpdateKind::EditComment,
    )
    .await
}

async fn authenticated_update(
    pool: PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    headers: HeaderMap,
    request: PhoneCommand<registration_update::UpdateRegistration>,
    kind: UpdateKind,
) -> Result<(StatusCode, Json<RegistrationResult>), StatusCode> {
    if Some(authenticate(&pool, &headers).await?) != request.command.installation_id {
        return Err(StatusCode::FORBIDDEN);
    }
    let result = registration_update::update_submission(
        &pool,
        contest_id,
        team_id,
        kind,
        &request.command,
        true,
        request.submission()?,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((operation_status(&result), Json(result)))
}

async fn hello() -> Json<Hello> {
    Json(Hello {
        service: "icpc-check-in",
    })
}

fn secret_hash(secret: &str) -> Option<String> {
    if secret.len() != 64 || !secret.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("{:x}", Sha256::digest(secret.as_bytes())))
}

async fn create_installation(
    State(pool): State<PgPool>,
    Json(request): Json<CreateInstallation>,
) -> Result<(StatusCode, Json<InstallationCreated>), StatusCode> {
    let name = request.display_name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let hash = secret_hash(&request.secret).ok_or(StatusCode::BAD_REQUEST)?;
    let existing = sqlx::query(
        "SELECT display_name, secret_hash, public_code FROM registrar_installations WHERE id = $1",
    )
    .bind(request.installation_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if let Some(row) = existing {
        if row.get::<String, _>("secret_hash") != hash
            || row.get::<String, _>("display_name") != name
        {
            return Err(StatusCode::CONFLICT);
        }
        return Ok((
            StatusCode::OK,
            Json(InstallationCreated {
                installation_id: request.installation_id,
                public_code: row.get("public_code"),
            }),
        ));
    }
    let mut assigned = None;
    for _ in 0..8 {
        let code: Option<String> = sqlx::query_scalar("SELECT lpad(candidate::text, 4, '0') FROM generate_series(0, 9999) AS candidate WHERE NOT EXISTS (SELECT 1 FROM registrar_installations WHERE public_code = lpad(candidate::text, 4, '0')) ORDER BY random() LIMIT 1")
            .fetch_optional(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let Some(code) = code else { break };
        let row = sqlx::query("INSERT INTO registrar_installations (id, display_name, secret_hash, public_code) VALUES ($1,$2,$3,$4) ON CONFLICT (public_code) DO NOTHING RETURNING public_code")
            .bind(request.installation_id).bind(name).bind(&hash).bind(&code)
            .fetch_optional(&pool).await.map_err(|_| StatusCode::CONFLICT)?;
        if row.is_some() {
            assigned = Some(code);
            break;
        }
    }
    let public_code = assigned.ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    Ok((
        StatusCode::CREATED,
        Json(InstallationCreated {
            installation_id: request.installation_id,
            public_code,
        }),
    ))
}

pub async fn authenticate(pool: &PgPool, headers: &HeaderMap) -> Result<Uuid, StatusCode> {
    let secret = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let hash = secret_hash(secret).ok_or(StatusCode::UNAUTHORIZED)?;
    let id: Uuid =
        sqlx::query_scalar("SELECT id FROM registrar_installations WHERE secret_hash = $1")
            .bind(hash)
            .fetch_optional(pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::UNAUTHORIZED)?;
    sqlx::query("UPDATE registrar_installations SET last_seen_at = now() WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(id)
}

#[derive(Clone, Copy)]
pub enum ContestPermission {
    Registration,
    HallAdmission,
}

impl ContestPermission {
    fn as_str(self) -> &'static str {
        match self {
            Self::Registration => "registration",
            Self::HallAdmission => "hall_admission",
        }
    }
}

pub async fn has_contest_permission(
    tx: &mut Transaction<'_, Postgres>,
    installation_id: Uuid,
    contest_id: Uuid,
    permission: ContestPermission,
) -> Result<bool, String> {
    if !active_installation(tx, installation_id).await? {
        return Ok(false);
    }
    let grant: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM contest_access_grants
         WHERE installation_id = $1 AND contest_id = $2 AND revoked_at IS NULL
           AND $3 = ANY(permissions) FOR SHARE",
    )
    .bind(installation_id)
    .bind(contest_id)
    .bind(permission.as_str())
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(grant.is_some())
}

async fn active_installation(
    tx: &mut Transaction<'_, Postgres>,
    installation_id: Uuid,
) -> Result<bool, String> {
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM registrar_installations WHERE id = $1 AND revoked_at IS NULL FOR SHARE",
    )
    .bind(installation_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(active.is_some())
}

// Any active grant may read the complete contest and conflict details.
pub async fn has_contest_grant(
    tx: &mut Transaction<'_, Postgres>,
    installation_id: Uuid,
    contest_id: Uuid,
) -> Result<bool, String> {
    if !active_installation(tx, installation_id).await? {
        return Ok(false);
    }
    let grant: Option<Uuid> = sqlx::query_scalar("SELECT id FROM contest_access_grants WHERE installation_id = $1 AND contest_id = $2 AND revoked_at IS NULL FOR SHARE")
        .bind(installation_id).bind(contest_id).fetch_optional(&mut **tx).await.map_err(|e| e.to_string())?;
    Ok(grant.is_some())
}

pub struct DeniedOperation<'a> {
    pub contest_id: Uuid,
    pub team_id: Uuid,
    pub installation_id: Uuid,
    pub operation_id: Uuid,
    pub kind: &'a str,
    pub hash: &'a str,
    pub payload: serde_json::Value,
}

pub async fn record_permission_denied(
    tx: &mut Transaction<'_, Postgres>,
    operation: DeniedOperation<'_>,
) -> Result<RegistrationResult, String> {
    let response = RegistrationResult {
        operation_id: operation.operation_id,
        outcome: "rejected".into(),
        registration_id: None,
        version: None,
        status: None,
        current_source_revision: None,
        reason: Some("permission_denied".into()),
        conflict_id: None,
    };
    let value = serde_json::to_value(&response).map_err(|e| e.to_string())?;
    let inserted = sqlx::query("INSERT INTO client_operations (operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,$2,$3,$4,$5,$6,$7,'rejected',$8) ON CONFLICT (operation_id) DO NOTHING RETURNING operation_id")
        .bind(operation.operation_id).bind(operation.installation_id).bind(operation.contest_id).bind(operation.team_id)
        .bind(operation.kind).bind(operation.hash).bind(operation.payload).bind(value)
        .fetch_optional(&mut **tx).await.map_err(|e| e.to_string())?;
    if inserted.is_some() {
        return Ok(response);
    }
    let existing = sqlx::query(
        "SELECT request_hash, response_payload FROM client_operations WHERE operation_id = $1",
    )
    .bind(operation.operation_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    if existing.get::<String, _>("request_hash") != operation.hash {
        return Ok(RegistrationResult {
            reason: Some("operation_id_reused".into()),
            ..response
        });
    }
    serde_json::from_value(existing.get("response_payload")).map_err(|e| e.to_string())
}

async fn status(
    State(pool): State<PgPool>,
    headers: HeaderMap,
) -> Result<Json<InstallationStatus>, StatusCode> {
    let id = authenticate(&pool, &headers).await?;
    let installation = sqlx::query("SELECT display_name, public_code, revoked_at IS NOT NULL AS revoked FROM registrar_installations WHERE id = $1")
        .bind(id).fetch_one(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let contests = sqlx::query("SELECT c.id, c.name, g.permissions FROM contest_access_grants g JOIN contests c ON c.id = g.contest_id WHERE g.installation_id = $1 AND g.revoked_at IS NULL AND EXISTS (SELECT 1 FROM registrar_installations i WHERE i.id = $1 AND i.revoked_at IS NULL) ORDER BY c.name")
        .bind(id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_iter().map(|row| ContestAccess { id: row.get("id"), name: row.get("name"), permissions: row.get("permissions") }).collect();
    let contest_requests = sqlx::query("SELECT r.id, r.contest_id AS resource_id, c.name AS resource_name, r.state FROM contest_access_requests r JOIN contests c ON c.id = r.contest_id WHERE r.installation_id = $1 ORDER BY r.requested_at DESC")
        .bind(id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_iter().map(|row| PendingAccess { id: row.get("id"), resource_id: row.get("resource_id"), resource_name: row.get("resource_name"), state: row.get("state") }).collect();
    let mut badges: Vec<BadgeAccess> = sqlx::query("SELECT badge_sheet_id, role FROM badge_access_grants WHERE installation_id = $1 AND revoked_at IS NULL AND EXISTS (SELECT 1 FROM registrar_installations i WHERE i.id = $1 AND i.revoked_at IS NULL)")
        .bind(id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_iter().map(|row| BadgeAccess { id: row.get("badge_sheet_id"), role: row.get("role") }).collect();
    if !installation.get::<bool, _>("revoked") {
        for row in sqlx::query("SELECT DISTINCT c.badge_sheet_id FROM contest_access_grants g JOIN contests c ON c.id = g.contest_id WHERE g.installation_id = $1 AND g.revoked_at IS NULL AND 'registration' = ANY(g.permissions) AND c.badge_sheet_id IS NOT NULL")
            .bind(id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
            let badge_id: Uuid = row.get("badge_sheet_id");
            if !badges.iter().any(|badge| badge.id == badge_id) {
                badges.push(BadgeAccess { id: badge_id, role: "registrar".into() });
            }
        }
    }
    let badge_requests = sqlx::query("SELECT r.id, r.badge_sheet_id AS resource_id, 'BADGES' AS resource_name, r.state FROM badge_access_requests r WHERE r.installation_id = $1 ORDER BY r.requested_at DESC")
        .bind(id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_iter().map(|row| PendingAccess { id: row.get("id"), resource_id: row.get("resource_id"), resource_name: row.get("resource_name"), state: row.get("state") }).collect();
    Ok(Json(InstallationStatus {
        id,
        display_name: installation.get("display_name"),
        public_code: installation.get("public_code"),
        display_offset_minutes: crate::display_time::current(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        revoked: installation.get("revoked"),
        contests,
        contest_requests,
        badges,
        badge_requests,
    }))
}

async fn request_contest(
    State(pool): State<PgPool>,
    headers: HeaderMap,
    Json(request): Json<InvitationRequest>,
) -> Result<(StatusCode, Json<RequestCreated>), StatusCode> {
    if request.code.is_empty() || request.code.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let id = authenticate(&pool, &headers).await?;
    let rows = sqlx::query("SELECT contest_id, code_hash FROM contest_invitation_codes")
        .fetch_all(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut matches = Vec::new();
    for row in rows {
        if admin_auth::verify_password(request.code.clone(), row.get("code_hash"))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        {
            matches.push(row.get::<Uuid, _>("contest_id"));
        }
    }
    if matches.len() != 1 {
        return Err(StatusCode::BAD_REQUEST);
    }
    create_request(&pool, id, matches[0], false).await
}

async fn request_badges(
    State(pool): State<PgPool>,
    headers: HeaderMap,
    Json(request): Json<InvitationRequest>,
) -> Result<(StatusCode, Json<RequestCreated>), StatusCode> {
    if request.code.is_empty() || request.code.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let id = authenticate(&pool, &headers).await?;
    let rows = sqlx::query("SELECT badge_sheet_id, code_hash FROM badge_invitation_codes")
        .fetch_all(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut matches = Vec::new();
    for row in rows {
        if admin_auth::verify_password(request.code.clone(), row.get("code_hash"))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        {
            matches.push(row.get::<Uuid, _>("badge_sheet_id"));
        }
    }
    if matches.len() != 1 {
        return Err(StatusCode::BAD_REQUEST);
    }
    create_request(&pool, id, matches[0], true).await
}

async fn create_request(
    pool: &PgPool,
    installation_id: Uuid,
    resource_id: Uuid,
    badge: bool,
) -> Result<(StatusCode, Json<RequestCreated>), StatusCode> {
    let table = if badge {
        "badge_access_requests"
    } else {
        "contest_access_requests"
    };
    let column = if badge {
        "badge_sheet_id"
    } else {
        "contest_id"
    };
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let installation = sqlx::query("SELECT display_name, revoked_at IS NOT NULL AS revoked FROM registrar_installations WHERE id = $1 FOR UPDATE")
        .bind(installation_id).fetch_one(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if installation.get::<bool, _>("revoked") {
        return Err(StatusCode::FORBIDDEN);
    }
    let grant_table = if badge {
        "badge_access_grants"
    } else {
        "contest_access_grants"
    };
    let already_granted: bool = sqlx::query_scalar(&format!("SELECT EXISTS(SELECT 1 FROM {grant_table} WHERE installation_id = $1 AND {column} = $2 AND revoked_at IS NULL)"))
        .bind(installation_id).bind(resource_id).fetch_one(&mut *tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if already_granted {
        return Err(StatusCode::CONFLICT);
    }
    let existing: Option<Uuid> = sqlx::query_scalar(&format!(
        "SELECT id FROM {table} WHERE installation_id = $1 AND {column} = $2 AND state = 'pending'"
    ))
    .bind(installation_id)
    .bind(resource_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if let Some(id) = existing {
        return Ok((
            StatusCode::OK,
            Json(RequestCreated {
                request_id: id,
                state: "pending",
            }),
        ));
    }
    let id = Uuid::new_v4();
    sqlx::query(&format!("INSERT INTO {table} (id, installation_id, {column}, display_name_snapshot, state) VALUES ($1,$2,$3,$4,'pending')"))
        .bind(id).bind(installation_id).bind(resource_id)
        .bind(installation.get::<String, _>("display_name"))
        .execute(&mut *tx).await.map_err(|_| StatusCode::CONFLICT)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        StatusCode::CREATED,
        Json(RequestCreated {
            request_id: id,
            state: "pending",
        }),
    ))
}
