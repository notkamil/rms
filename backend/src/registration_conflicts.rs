use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    installation_access,
    registration_domain::{ParticipantChangeInput, RecordedChange, validate_changes},
};

/// The editable registration state sent to a resolver. Source team fields are
/// intentionally separate: resolving a conflict must not edit the imported roster.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RegistrationSnapshot {
    pub version: i64,
    pub source_revision: i64,
    pub participant_changes: Vec<ParticipantChangeInput>,
    pub free_comment: String,
    pub received_materials: Vec<String>,
}

impl RegistrationSnapshot {
    pub fn empty(source_revision: i64) -> Self {
        Self {
            version: 0,
            source_revision,
            participant_changes: Vec::new(),
            free_comment: String::new(),
            received_materials: Vec::new(),
        }
    }

    pub fn normalize(&mut self) {
        self.free_comment = self.free_comment.trim().to_owned();
        self.participant_changes.sort_by_key(|item| item.slot_no);
        self.received_materials.sort();
    }
}

pub async fn normalized_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    team_id: Uuid,
    mut snapshot: RegistrationSnapshot,
) -> Result<RegistrationSnapshot, String> {
    if snapshot.version < 0 || snapshot.source_revision <= 0 {
        return Err("invalid_snapshot_version".into());
    }
    let mut slots: [Option<String>; 3] = [None, None, None];
    for row in sqlx::query("SELECT slot_no, original_name FROM team_slots WHERE team_id = $1")
        .bind(team_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(|e| e.to_string())?
    {
        let slot: i16 = row.get("slot_no");
        slots[(slot - 1) as usize] = row.get("original_name");
    }
    snapshot.participant_changes = validate_changes(&slots, &snapshot.participant_changes)
        .map_err(str::to_owned)?
        .into_iter()
        .map(change_input)
        .collect();
    snapshot.normalize();
    if snapshot
        .received_materials
        .windows(2)
        .any(|pair| pair[0] == pair[1])
    {
        return Err("duplicate_material".into());
    }
    Ok(snapshot)
}

pub async fn historical_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    team_id: Uuid,
    version: i64,
    source_revision: i64,
) -> Result<RegistrationSnapshot, String> {
    if version == 0 {
        return Ok(RegistrationSnapshot::empty(source_revision));
    }
    let state: Option<serde_json::Value> = sqlx::query_scalar("SELECT a.after_state FROM registration_audit a JOIN registrations r ON r.id = a.registration_id WHERE r.team_id = $1 AND a.after_state ->> 'version' = $2 ORDER BY a.created_at DESC LIMIT 1")
        .bind(team_id).bind(version.to_string()).fetch_optional(&mut **tx).await.map_err(|e| e.to_string())?;
    let state = state.ok_or("base_snapshot_unavailable")?;
    let mut snapshot = RegistrationSnapshot {
        version,
        source_revision,
        participant_changes: serde_json::from_value(
            state
                .get("participant_changes")
                .cloned()
                .ok_or("base_snapshot_unavailable")?,
        )
        .map_err(|e| e.to_string())?,
        free_comment: state
            .get("free_comment")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        received_materials: serde_json::from_value(
            state
                .get("received_materials")
                .cloned()
                .ok_or("base_snapshot_unavailable")?,
        )
        .map_err(|e| e.to_string())?,
    };
    snapshot.normalize();
    Ok(snapshot)
}

fn change_input(change: RecordedChange) -> ParticipantChangeInput {
    ParticipantChangeInput {
        slot_no: change.slot_no,
        kind: change.kind,
        absence_reason_code: None,
        absence_reason_details: None,
        replacement_name: change.replacement_name,
        replacement_surname: change.replacement_surname,
        absence_reason_text: change.absence_reason_text,
        replacement_reason_text: change.replacement_reason_text,
    }
}

pub fn recorded_as_input(change: RecordedChange) -> ParticipantChangeInput {
    change_input(change)
}

/// Read while the owning team row is locked by the caller.
pub async fn current_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    team_id: Uuid,
    source_revision: i64,
) -> Result<RegistrationSnapshot, String> {
    let registration =
        sqlx::query("SELECT id, version, free_comment FROM registrations WHERE team_id = $1")
            .bind(team_id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| e.to_string())?;
    let Some(registration) = registration else {
        return Ok(RegistrationSnapshot::empty(source_revision));
    };
    let registration_id: Uuid = registration.get("id");
    let changes = sqlx::query("SELECT slot_no, kind, original_name_snapshot, absence_reason_text, replacement_reason_text, replacement_name, replacement_surname FROM participant_changes WHERE registration_id = $1 AND active ORDER BY slot_no")
        .bind(registration_id).fetch_all(&mut **tx).await.map_err(|e| e.to_string())?;
    let mut participant_changes = Vec::with_capacity(changes.len());
    for row in changes {
        participant_changes.push(change_input(RecordedChange {
            slot_no: row.get("slot_no"),
            kind: crate::registration_domain::ChangeKind::from_db(&row.get::<String, _>("kind"))?,
            original_name_snapshot: row.get("original_name_snapshot"),
            absence_reason_text: row.get("absence_reason_text"),
            replacement_reason_text: row.get("replacement_reason_text"),
            replacement_name: row.get("replacement_name"),
            replacement_surname: row.get("replacement_surname"),
        }));
    }
    let received_materials = sqlx::query_scalar::<_, String>("SELECT mt.key FROM registration_materials rm JOIN material_types mt ON mt.id = rm.material_type_id WHERE rm.registration_id = $1 AND rm.received ORDER BY mt.key")
        .bind(registration_id).fetch_all(&mut **tx).await.map_err(|e| e.to_string())?;
    Ok(RegistrationSnapshot {
        version: registration.get("version"),
        source_revision,
        participant_changes,
        free_comment: registration.get("free_comment"),
        received_materials,
    })
}

#[derive(Debug, Serialize)]
pub struct ConflictActor {
    pub kind: String,
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct ConflictDetail {
    pub id: Uuid,
    pub contest_id: Uuid,
    pub team_id: Uuid,
    pub team_number: String,
    pub operation_id: Uuid,
    pub kind: String,
    pub base_snapshot: RegistrationSnapshot,
    pub current_snapshot: RegistrationSnapshot,
    pub proposed_snapshot: RegistrationSnapshot,
    pub author: ConflictActor,
    pub current_author: Option<ConflictActor>,
    pub current_accepted_at: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
    pub resolution_operation_id: Option<Uuid>,
    pub source_context: SourceContext,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SourceContext {
    pub team_name: String,
    pub university: String,
    pub slots: Vec<Option<String>>,
}

fn read_detail(row: sqlx::postgres::PgRow) -> Result<ConflictDetail, String> {
    let read_snapshot = |name| {
        serde_json::from_value(row.get::<serde_json::Value, _>(name))
            .map_err(|e| format!("invalid stored conflict snapshot: {e}"))
    };
    let current_author_kind: Option<String> = row.get("current_author_kind");
    let current_author_id: Option<Uuid> = row.get("current_author_id");
    let current_author_name: Option<String> = row.get("current_author_name");
    Ok(ConflictDetail {
        id: row.get("id"),
        contest_id: row.get("contest_id"),
        team_id: row.get("team_id"),
        team_number: row.get("team_number"),
        operation_id: row.get("operation_id"),
        kind: row.get("kind"),
        base_snapshot: read_snapshot("base_snapshot")?,
        current_snapshot: read_snapshot("current_snapshot")?,
        proposed_snapshot: read_snapshot("proposed_snapshot")?,
        author: ConflictActor {
            kind: "registrar".into(),
            id: row.get("author_installation_id"),
            name: row.get("author_name"),
        },
        current_author: match (current_author_kind, current_author_id, current_author_name) {
            (Some(kind), Some(id), Some(name)) => Some(ConflictActor { kind, id, name }),
            _ => None,
        },
        current_accepted_at: row.get("current_accepted_at"),
        created_at: row.get("created_at"),
        resolved_at: row.get("resolved_at"),
        resolution_operation_id: row.get("resolution_operation_id"),
        source_context: serde_json::from_value(row.get("source_context"))
            .map_err(|e| format!("invalid source context: {e}"))?,
    })
}

const DETAIL_SQL: &str = "SELECT c.id, c.contest_id, c.team_id, t.number::text AS team_number, c.operation_id, c.kind, c.base_snapshot, c.current_snapshot, c.proposed_snapshot, c.author_installation_id, c.author_name, c.current_author_kind, c.current_author_id, c.current_author_name, to_char(c.current_accepted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS current_accepted_at, to_char(c.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, to_char(c.resolved_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS resolved_at, c.resolution_operation_id, jsonb_build_object('team_name', t.name, 'university', t.univ, 'slots', (SELECT jsonb_agg(s.original_name ORDER BY n.slot_no) FROM generate_series(1,3) n(slot_no) LEFT JOIN team_slots s ON s.team_id = t.id AND s.slot_no = n.slot_no)) AS source_context FROM sync_conflicts c JOIN teams t ON t.id = c.team_id";

pub async fn detail(pool: &PgPool, id: Uuid) -> Result<Option<ConflictDetail>, String> {
    let sql = format!("{DETAIL_SQL} WHERE c.id = $1");
    sqlx::query(&sql)
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| e.to_string())?
        .map(read_detail)
        .transpose()
}

pub async fn unresolved(pool: &PgPool) -> Result<Vec<ConflictDetail>, String> {
    let sql = format!("{DETAIL_SQL} WHERE c.resolved_at IS NULL ORDER BY c.created_at, c.id");
    sqlx::query(&sql)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(read_detail)
        .collect()
}

pub async fn open_for_team(
    tx: &mut Transaction<'_, Postgres>,
    team_id: Uuid,
) -> Result<Option<Uuid>, String> {
    sqlx::query_scalar("SELECT id FROM sync_conflicts WHERE team_id = $1 AND resolved_at IS NULL")
        .bind(team_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
pub async fn record(
    tx: &mut Transaction<'_, Postgres>,
    contest_id: Uuid,
    team_id: Uuid,
    id: Uuid,
    operation_id: Uuid,
    installation_id: Uuid,
    base: &RegistrationSnapshot,
    current: &RegistrationSnapshot,
    proposed: &RegistrationSnapshot,
) -> Result<Uuid, String> {
    if open_for_team(tx, team_id).await?.is_some() {
        return Err("team_conflict_unresolved".into());
    }
    let author: String = sqlx::query_scalar(
        "SELECT display_name || '#' || public_code FROM registrar_installations WHERE id = $1",
    )
    .bind(installation_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    let current_author = sqlx::query("SELECT r.last_changed_by_kind, r.last_changed_by_id, COALESCE(i.display_name || '#' || i.public_code, 'admin:' || a.username) AS name FROM registrations r LEFT JOIN registrar_installations i ON r.last_changed_by_kind = 'registrar' AND i.id = r.last_changed_by_id LEFT JOIN admin_accounts a ON r.last_changed_by_kind = 'admin' AND a.id = r.last_changed_by_id WHERE r.team_id = $1")
        .bind(team_id).fetch_optional(&mut **tx).await.map_err(|e| e.to_string())?;
    sqlx::query("INSERT INTO sync_conflicts (id, contest_id, team_id, operation_id, kind, base_snapshot, current_snapshot, proposed_snapshot, author_installation_id, author_name, current_author_kind, current_author_id, current_author_name, current_accepted_at) VALUES ($1,$2,$3,$4,'device_device',$5,$6,$7,$8,$9,$10,$11,$12,(SELECT updated_at FROM registrations WHERE team_id = $3))")
        .bind(id).bind(contest_id).bind(team_id).bind(operation_id)
        .bind(serde_json::to_value(base).map_err(|e| e.to_string())?)
        .bind(serde_json::to_value(current).map_err(|e| e.to_string())?)
        .bind(serde_json::to_value(proposed).map_err(|e| e.to_string())?)
        .bind(installation_id).bind(author)
        .bind(current_author.as_ref().map(|r| r.get::<String,_>("last_changed_by_kind")))
        .bind(current_author.as_ref().map(|r| r.get::<Uuid,_>("last_changed_by_id")))
        .bind(current_author.as_ref().and_then(|r| r.get::<Option<String>,_>("name")))
        .execute(&mut **tx).await.map_err(|e| e.to_string())?;
    Ok(id)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ResolutionRequest {
    pub operation_id: Uuid,
    #[serde(default)]
    pub installation_id: Option<Uuid>,
    pub expected_current_version: i64,
    pub chosen_snapshot: RegistrationSnapshot,
}

pub fn phone_router(pool: PgPool) -> Router {
    Router::new()
        .route(
            "/api/contests/{contest_id}/conflicts/{id}",
            get(phone_detail).post(phone_resolve),
        )
        .route(
            "/api/contests/{contest_id}/conflicts/{id}/resolve",
            axum::routing::post(phone_resolve),
        )
        .with_state(pool)
}

pub(crate) fn admin_router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/registration-conflicts", get(admin_list))
        .route(
            "/api/admin/registration-conflicts/{id}",
            get(admin_detail).post(admin_resolve),
        )
        .route(
            "/api/admin/registration-conflicts/{id}/resolve",
            axum::routing::post(admin_resolve),
        )
}

async fn phone_detail(
    State(pool): State<PgPool>,
    Path((contest_id, id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<ConflictDetail>, StatusCode> {
    let actor = installation_access::authenticate(&pool, &headers).await?;
    let conflict = detail(&pool, id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if conflict.contest_id != contest_id {
        return Err(StatusCode::NOT_FOUND);
    }
    let permitted: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contest_access_grants g JOIN registrar_installations i ON i.id = g.installation_id WHERE g.installation_id = $1 AND g.contest_id = $2 AND g.revoked_at IS NULL AND i.revoked_at IS NULL)")
        .bind(actor).bind(contest_id).fetch_one(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !permitted {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(Json(conflict))
}

async fn admin_list(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ConflictDetail>>, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    unresolved(&state.pool)
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn admin_detail(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<ConflictDetail>, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    detail(&state.pool, id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

async fn phone_resolve(
    State(pool): State<PgPool>,
    Path((contest_id, id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<installation_access::PhoneCommand<ResolutionRequest>>,
) -> Result<(StatusCode, Json<crate::registration::RegistrationResult>), StatusCode> {
    let actor = installation_access::authenticate(&pool, &headers).await?;
    if request.command.installation_id != Some(actor) {
        return Err(StatusCode::FORBIDDEN);
    }
    let result = crate::registration_update::resolve_submission(
        &pool,
        contest_id,
        id,
        &request.command,
        "registrar",
        actor,
        request.submission()?,
    )
    .await
    .map_err(resolve_error_status)?;
    Ok((resolution_status(&result), Json(result)))
}

async fn admin_resolve(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<ResolutionRequest>,
) -> Result<(StatusCode, Json<crate::registration::RegistrationResult>), StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    let conflict = detail(&state.pool, id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let result = crate::registration_update::resolve_conflict(
        &state.pool,
        conflict.contest_id,
        id,
        &request,
        "admin",
        session.admin.id,
    )
    .await
    .map_err(resolve_error_status)?;
    Ok((resolution_status(&result), Json(result)))
}

fn resolve_error_status(error: String) -> StatusCode {
    if error == "conflict_not_found" {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

fn resolution_status(result: &crate::registration::RegistrationResult) -> StatusCode {
    match result.outcome.as_str() {
        "accepted" => StatusCode::OK,
        "conflict" => StatusCode::CONFLICT,
        _ if matches!(
            result.reason.as_deref(),
            Some("conflict_already_resolved" | "base_version_mismatch")
        ) =>
        {
            StatusCode::CONFLICT
        }
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    }
}
