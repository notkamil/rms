use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::admin_auth::{self, AuthState};

struct AuditEvent<'a> {
    admin_id: Uuid,
    action: &'a str,
    kind: Option<&'a str>,
    resource_id: Option<Uuid>,
    installation_id: Option<Uuid>,
    request_id: Option<Uuid>,
    grant_id: Option<Uuid>,
    details: serde_json::Value,
}

async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    event: AuditEvent<'_>,
) -> Result<(), StatusCode> {
    sqlx::query("INSERT INTO installation_access_audit (id, admin_id, action, resource_kind, resource_id, installation_id, request_id, grant_id, details) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(Uuid::new_v4()).bind(event.admin_id).bind(event.action).bind(event.kind).bind(event.resource_id)
        .bind(event.installation_id).bind(event.request_id).bind(event.grant_id).bind(event.details)
        .execute(&mut **tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(())
}

#[derive(Deserialize)]
struct SetCode {
    kind: String,
    resource_id: Uuid,
    code: String,
}

#[derive(Deserialize)]
struct Decision {
    kind: String,
    decision: String,
    role: Option<String>,
    #[serde(default, deserialize_with = "permissions_array")]
    permissions: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct GrantAction {
    kind: String,
    action: String,
    #[serde(default, deserialize_with = "permissions_array")]
    permissions: Option<Vec<String>>,
}

// Only a missing field denotes a legacy request. An explicit null is invalid.
fn permissions_array<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Vec::<String>::deserialize(d).map(Some)
}

fn validated_permissions(mut permissions: Vec<String>) -> Result<Vec<String>, StatusCode> {
    permissions.sort_by_key(|permission| permission != "registration");
    match permissions.as_slice() {
        [one] if matches!(one.as_str(), "registration" | "hall_admission") => Ok(permissions),
        [first, second] if first == "registration" && second == "hall_admission" => Ok(permissions),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

#[derive(Serialize)]
struct AccessRequestView {
    id: Uuid,
    kind: &'static str,
    installation_id: Uuid,
    display_name: String,
    resource_id: Uuid,
    resource_name: String,
    state: String,
}

#[derive(Serialize)]
struct GrantView {
    id: Uuid,
    kind: &'static str,
    installation_id: Uuid,
    display_name: String,
    resource_id: Uuid,
    resource_name: String,
    role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    permissions: Option<Vec<String>>,
}

#[derive(Serialize)]
struct AccessOverview {
    resources: Vec<AccessResource>,
    requests: Vec<AccessRequestView>,
    grants: Vec<GrantView>,
}

#[derive(Serialize)]
struct AccessResource {
    id: Uuid,
    kind: &'static str,
    name: String,
    code_configured: bool,
    code_value: Option<String>,
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/access", get(overview))
        .route("/api/admin/access/code", post(set_code))
        .route("/api/admin/access/requests/{id}/decision", post(decide))
        .route("/api/admin/access/grants/{id}/action", post(change_grant))
        .route(
            "/api/admin/access/installations/{id}/revoke",
            post(revoke_installation),
        )
}

async fn overview(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<AccessOverview>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let mut resources = Vec::new();
    for row in sqlx::query("SELECT c.id, c.name, code.contest_id IS NOT NULL AS code_configured, code.code_value FROM contests c LEFT JOIN contest_invitation_codes code ON code.contest_id = c.id ORDER BY c.name")
        .fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        resources.push(AccessResource { id: row.get("id"), kind: "contest", name: row.get("name"), code_configured: row.get("code_configured"), code_value: row.get("code_value") });
    }
    for row in sqlx::query("SELECT b.id, code.badge_sheet_id IS NOT NULL AS code_configured, code.code_value FROM badge_sheets b LEFT JOIN badge_invitation_codes code ON code.badge_sheet_id = b.id ORDER BY b.id")
        .fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        resources.push(AccessResource { id: row.get("id"), kind: "badges", name: "BADGES".into(), code_configured: row.get("code_configured"), code_value: row.get("code_value") });
    }
    let mut requests = Vec::new();
    for row in sqlx::query("SELECT r.id, r.installation_id, r.display_name_snapshot || '#' || i.public_code AS display_name_snapshot, r.contest_id AS resource_id, c.name AS resource_name, r.state FROM contest_access_requests r JOIN registrar_installations i ON i.id = r.installation_id JOIN contests c ON c.id = r.contest_id ORDER BY r.requested_at DESC")
        .fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        requests.push(AccessRequestView { id: row.get("id"), kind: "contest", installation_id: row.get("installation_id"), display_name: row.get("display_name_snapshot"), resource_id: row.get("resource_id"), resource_name: row.get("resource_name"), state: row.get("state") });
    }
    for row in sqlx::query("SELECT r.id, r.installation_id, r.display_name_snapshot || '#' || i.public_code AS display_name_snapshot, r.badge_sheet_id AS resource_id, r.state FROM badge_access_requests r JOIN registrar_installations i ON i.id = r.installation_id ORDER BY r.requested_at DESC")
        .fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        requests.push(AccessRequestView { id: row.get("id"), kind: "badges", installation_id: row.get("installation_id"), display_name: row.get("display_name_snapshot"), resource_id: row.get("resource_id"), resource_name: "BADGES".into(), state: row.get("state") });
    }
    let mut grants = Vec::new();
    for row in sqlx::query("SELECT g.id, g.installation_id, i.display_name || '#' || i.public_code AS display_name, g.contest_id AS resource_id, c.name AS resource_name, g.permissions FROM contest_access_grants g JOIN registrar_installations i ON i.id = g.installation_id JOIN contests c ON c.id = g.contest_id WHERE g.revoked_at IS NULL AND i.revoked_at IS NULL")
        .fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        grants.push(GrantView { id: row.get("id"), kind: "contest", installation_id: row.get("installation_id"), display_name: row.get("display_name"), resource_id: row.get("resource_id"), resource_name: row.get("resource_name"), role: "registrar".into(), permissions: Some(row.get("permissions")) });
    }
    for row in sqlx::query("SELECT g.id, g.installation_id, i.display_name || '#' || i.public_code AS display_name, g.badge_sheet_id AS resource_id, g.role FROM badge_access_grants g JOIN registrar_installations i ON i.id = g.installation_id WHERE g.revoked_at IS NULL AND i.revoked_at IS NULL")
        .fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
        grants.push(GrantView { id: row.get("id"), kind: "badges", installation_id: row.get("installation_id"), display_name: row.get("display_name"), resource_id: row.get("resource_id"), resource_name: "BADGES".into(), role: row.get("role"), permissions: None });
    }
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    Ok((
        response_headers,
        Json(AccessOverview {
            resources,
            requests,
            grants,
        }),
    ))
}

async fn set_code(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<SetCode>,
) -> Result<StatusCode, StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    let code = request.code.trim();
    if code.is_empty() || code.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let hash = admin_auth::hash_password(code.to_owned()).await?;
    let (table, column) = match request.kind.as_str() {
        "contest" => ("contest_invitation_codes", "contest_id"),
        "badges" => ("badge_invitation_codes", "badge_sheet_id"),
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    for row in sqlx::query(&format!(
        "SELECT {column} AS resource_id, code_hash FROM {table} WHERE {column} <> $1"
    ))
    .bind(request.resource_id)
    .fetch_all(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        if admin_auth::verify_password(code.to_owned(), row.get("code_hash")).await? {
            return Err(StatusCode::CONFLICT);
        }
    }
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if request.kind == "contest" {
        sqlx::query("INSERT INTO contest_invitation_codes (contest_id, code_hash, code_value, updated_by) VALUES ($1,$2,$3,$4) ON CONFLICT (contest_id) DO UPDATE SET code_hash = EXCLUDED.code_hash, code_value = EXCLUDED.code_value, updated_by = EXCLUDED.updated_by, updated_at = now()")
            .bind(request.resource_id).bind(hash).bind(code).bind(session.admin.id)
            .execute(&mut *tx).await.map_err(|_| StatusCode::BAD_REQUEST)?;
    } else {
        sqlx::query("INSERT INTO badge_invitation_codes (badge_sheet_id, code_hash, code_value, updated_by) VALUES ($1,$2,$3,$4) ON CONFLICT (badge_sheet_id) DO UPDATE SET code_hash = EXCLUDED.code_hash, code_value = EXCLUDED.code_value, updated_by = EXCLUDED.updated_by, updated_at = now()")
            .bind(request.resource_id).bind(hash).bind(code).bind(session.admin.id)
            .execute(&mut *tx).await.map_err(|_| StatusCode::BAD_REQUEST)?;
    }
    audit(
        &mut tx,
        AuditEvent {
            admin_id: session.admin.id,
            action: "code_rotated",
            kind: Some(&request.kind),
            resource_id: Some(request.resource_id),
            installation_id: None,
            request_id: None,
            grant_id: None,
            details: serde_json::json!({}),
        },
    )
    .await?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn decide(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<Decision>,
) -> Result<StatusCode, StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    if !matches!(request.decision.as_str(), "approved" | "rejected") {
        return Err(StatusCode::BAD_REQUEST);
    }
    if request.kind == "badges"
        && request.decision == "approved"
        && !matches!(request.role.as_deref(), Some("registrar" | "printer"))
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    if request.kind == "contest" && request.role.is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let permissions = if request.kind == "contest" && request.decision == "approved" {
        Some(validated_permissions(
            request
                .permissions
                .unwrap_or_else(|| vec!["registration".into()]),
        )?)
    } else if request.permissions.is_some() {
        return Err(StatusCode::BAD_REQUEST);
    } else {
        None
    };
    let (table, grant_table, column) = match request.kind.as_str() {
        "contest" => (
            "contest_access_requests",
            "contest_access_grants",
            "contest_id",
        ),
        "badges" => (
            "badge_access_requests",
            "badge_access_grants",
            "badge_sheet_id",
        ),
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let row = sqlx::query(&format!("SELECT r.installation_id, r.{column} AS resource_id, r.state, i.revoked_at IS NOT NULL AS revoked FROM {table} r JOIN registrar_installations i ON i.id = r.installation_id WHERE r.id = $1 FOR UPDATE OF r"))
        .bind(id).fetch_optional(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if row.get::<String, _>("state") != "pending" {
        return Err(StatusCode::CONFLICT);
    }
    if row.get::<bool, _>("revoked") {
        return Err(StatusCode::FORBIDDEN);
    }
    let installation_id: Uuid = row.get("installation_id");
    let resource_id: Uuid = row.get("resource_id");
    if request.decision == "approved" {
        if request.kind == "badges" {
            sqlx::query(&format!("INSERT INTO {grant_table} (id, installation_id, {column}, role, granted_by) VALUES ($1,$2,$3,$4,$5)"))
                .bind(Uuid::new_v4()).bind(installation_id).bind(resource_id)
                .bind(request.role.as_deref()).bind(session.admin.id).execute(&mut *tx).await
                .map_err(|_| StatusCode::CONFLICT)?;
        } else {
            sqlx::query("INSERT INTO contest_access_grants (id, installation_id, contest_id, granted_by, permissions) VALUES ($1,$2,$3,$4,$5)")
                .bind(Uuid::new_v4()).bind(installation_id).bind(resource_id)
                .bind(session.admin.id).bind(&permissions).execute(&mut *tx).await
                .map_err(|_| StatusCode::CONFLICT)?;
        }
    }
    if request.kind == "badges" {
        sqlx::query(&format!("UPDATE {table} SET state = $2, assigned_role = $3, reviewed_by = $4, reviewed_at = now() WHERE id = $1"))
            .bind(id).bind(&request.decision).bind(request.role.as_deref().filter(|_| request.decision == "approved"))
            .bind(session.admin.id).execute(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    } else {
        sqlx::query(&format!(
            "UPDATE {table} SET state = $2, reviewed_by = $3, reviewed_at = now() WHERE id = $1"
        ))
        .bind(id)
        .bind(&request.decision)
        .bind(session.admin.id)
        .execute(&mut *tx)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    audit(&mut tx, AuditEvent { admin_id: session.admin.id, action: if request.decision == "approved" { "request_approved" } else { "request_rejected" }, kind: Some(&request.kind), resource_id: Some(resource_id), installation_id: Some(installation_id), request_id: Some(id), grant_id: None, details: serde_json::json!({"role": request.role.as_deref().filter(|_| request.decision == "approved"), "permissions": permissions}) }).await?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_grant(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(request): Json<GrantAction>,
) -> Result<StatusCode, StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    let table = match request.kind.as_str() {
        "contest" => "contest_access_grants",
        "badges" => "badge_access_grants",
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let column = if request.kind == "contest" {
        "contest_id"
    } else {
        "badge_sheet_id"
    };
    let permissions = match (
        request.kind.as_str(),
        request.action.as_str(),
        request.permissions,
    ) {
        ("contest", "set_permissions", Some(values)) => Some(validated_permissions(values)?),
        (_, "set_permissions", _) | (_, _, Some(_)) => return Err(StatusCode::BAD_REQUEST),
        _ => None,
    };
    let statement = match request.action.as_str() {
        "set_permissions" => "UPDATE contest_access_grants g SET permissions = $2
                WHERE g.id = $1 AND g.revoked_at IS NULL
                  AND EXISTS (SELECT 1 FROM registrar_installations i
                              WHERE i.id = g.installation_id AND i.revoked_at IS NULL)
                RETURNING g.installation_id, g.contest_id AS resource_id"
            .to_owned(),
        "revoke" => format!(
            "UPDATE {table} SET revoked_at = now(), revoked_by = $2 WHERE id = $1 AND revoked_at IS NULL RETURNING installation_id, {column} AS resource_id"
        ),
        "promote_printer" if request.kind == "badges" => format!(
            "UPDATE {table} SET role = 'printer' WHERE id = $1 AND revoked_at IS NULL AND role = 'registrar' RETURNING installation_id, {column} AS resource_id"
        ),
        "demote_registrar" if request.kind == "badges" => format!(
            "UPDATE {table} SET role = 'registrar' WHERE id = $1 AND revoked_at IS NULL AND role = 'printer' RETURNING installation_id, {column} AS resource_id"
        ),
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut query = sqlx::query(&statement).bind(id);
    if request.action == "revoke" {
        query = query.bind(session.admin.id);
    } else if let Some(values) = &permissions {
        query = query.bind(values);
    }
    let changed = query
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::CONFLICT)?;
    audit(
        &mut tx,
        AuditEvent {
            admin_id: session.admin.id,
            action: match request.action.as_str() {
                "revoke" => "grant_revoked",
                "set_permissions" => "permissions_changed",
                "promote_printer" => "printer_promoted",
                "demote_registrar" => "printer_demoted",
                _ => unreachable!(),
            },
            kind: Some(&request.kind),
            resource_id: Some(changed.get("resource_id")),
            installation_id: Some(changed.get("installation_id")),
            request_id: None,
            grant_id: Some(id),
            details: match permissions {
                Some(values) => serde_json::json!({"permissions": values}),
                None => serde_json::json!({}),
            },
        },
    )
    .await?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn revoke_installation(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let changed = sqlx::query("UPDATE registrar_installations SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
        .bind(id).execute(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if changed.rows_affected() == 0 {
        return Err(StatusCode::CONFLICT);
    }
    audit(
        &mut tx,
        AuditEvent {
            admin_id: session.admin.id,
            action: "installation_revoked",
            kind: None,
            resource_id: None,
            installation_id: Some(id),
            request_id: None,
            grant_id: None,
            details: serde_json::json!({}),
        },
    )
    .await?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}
