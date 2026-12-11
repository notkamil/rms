//! Manual badge requests. Business state and Google delivery state are separate.
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::installation_access;

#[derive(Debug, Clone, Serialize)]
pub struct Category {
    pub id: Uuid,
    pub name: String,
    pub color_hex: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestView {
    pub id: Uuid,
    pub category: Category,
    pub number: Option<String>,
    pub name: Option<String>,
    pub surname: Option<String>,
    pub univ: Option<String>,
    pub team: Option<String>,
    pub source: String,
    pub created_by_name: Option<String>,
    pub contest_name: Option<String>,
    pub status: String,
    pub intended_status: String,
    pub version: i64,
    pub cancellation_queued: bool,
    pub delivery: String,
    pub delivery_reason: Option<String>,
    pub created_at: String,
    pub last_updated_at: String,
    pub by_whom: String,
}

#[derive(Debug, Serialize)]
struct HistoryEvent {
    id: Uuid,
    action: String,
    status: Option<String>,
    actor: Option<String>,
    created_at: String,
    before_state: Option<Value>,
    after_state: Value,
}

#[derive(Debug, Serialize)]
struct RequestDetail {
    #[serde(flatten)]
    request: RequestView,
    history: Vec<HistoryEvent>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct CreateRequest {
    pub id: Uuid,
    pub category_id: Uuid,
    pub number: Option<String>,
    pub name: Option<String>,
    pub surname: Option<String>,
    pub univ: Option<String>,
    pub team: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ListQuery {
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct StatusAction {
    id: Uuid,
    action: String,
    expected_version: i64,
}

pub fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/api/badges/{sheet_id}/categories", get(categories))
        .route(
            "/api/badges/{sheet_id}/requests",
            get(my_requests).post(create),
        )
        .route("/api/badges/{sheet_id}/requests/all", get(all_requests))
        .route("/api/badges/{sheet_id}/requests/{request_id}", get(detail))
        .route(
            "/api/badges/{sheet_id}/requests/{request_id}/actions",
            axum::routing::post(status_action),
        )
        .with_state(pool)
}

fn normalize(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

impl CreateRequest {
    pub(crate) fn normalized(mut self) -> Result<Self, StatusCode> {
        self.number = normalize(self.number);
        self.name = normalize(self.name);
        self.surname = normalize(self.surname);
        self.univ = normalize(self.univ);
        self.team = normalize(self.team);
        if self.name.is_none() && self.surname.is_none() {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        if [
            &self.number,
            &self.name,
            &self.surname,
            &self.univ,
            &self.team,
        ]
        .into_iter()
        .flatten()
        .any(|value| value.chars().count() > 256)
        {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        Ok(self)
    }
}

async fn access(
    tx: &mut Transaction<'_, Postgres>,
    installation_id: Uuid,
    sheet_id: Uuid,
) -> Result<bool, StatusCode> {
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM registrar_installations WHERE id = $1 AND revoked_at IS NULL FOR SHARE",
    )
    .bind(installation_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if active.is_none() {
        return Ok(false);
    }
    let direct: Option<Uuid> = sqlx::query_scalar("SELECT id FROM badge_access_grants WHERE installation_id = $1 AND badge_sheet_id = $2 AND revoked_at IS NULL FOR SHARE")
        .bind(installation_id).bind(sheet_id).fetch_optional(&mut **tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if direct.is_some() {
        return Ok(true);
    }
    let inherited: Option<Uuid> = sqlx::query_scalar("SELECT g.id FROM contest_access_grants g JOIN contests c ON c.id = g.contest_id WHERE g.installation_id = $1 AND c.badge_sheet_id = $2 AND g.revoked_at IS NULL AND 'registration' = ANY(g.permissions) LIMIT 1 FOR SHARE OF g")
        .bind(installation_id).bind(sheet_id).fetch_optional(&mut **tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(inherited.is_some())
}

async fn authorized<'a>(
    pool: &'a PgPool,
    headers: &HeaderMap,
    sheet_id: Uuid,
) -> Result<(Uuid, Transaction<'a, Postgres>), StatusCode> {
    let installation_id = installation_access::authenticate(pool, headers).await?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !access(&mut tx, installation_id, sheet_id).await? {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((installation_id, tx))
}

async fn is_printer(
    tx: &mut Transaction<'_, Postgres>,
    installation_id: Uuid,
    sheet_id: Uuid,
) -> Result<bool, StatusCode> {
    let grant: Option<Uuid> = sqlx::query_scalar("SELECT id FROM badge_access_grants WHERE installation_id = $1 AND badge_sheet_id = $2 AND role = 'printer' AND revoked_at IS NULL FOR SHARE")
        .bind(installation_id).bind(sheet_id).fetch_optional(&mut **tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(grant.is_some())
}

async fn categories(
    State(pool): State<PgPool>,
    Path(sheet_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<Vec<Category>>, StatusCode> {
    let (_, mut tx) = authorized(&pool, &headers, sheet_id).await?;
    let rows = sqlx::query("SELECT id, name, color_hex FROM badge_categories WHERE badge_sheet_id = $1 ORDER BY sort_order, name")
        .bind(sheet_id).fetch_all(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let result = rows
        .into_iter()
        .map(|row| Category {
            id: row.get("id"),
            name: row.get("name"),
            color_hex: row.get("color_hex"),
        })
        .collect();
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(result))
}

pub(crate) fn view(row: sqlx::postgres::PgRow) -> RequestView {
    RequestView {
        id: row.get("id"),
        category: Category {
            id: row.get("category_id"),
            name: row.get("category_name"),
            color_hex: row.get("color_hex"),
        },
        number: row.get("number"),
        name: row.get("name"),
        surname: row.get("surname"),
        univ: row.get("univ"),
        team: row.get("team"),
        source: row.get("source"),
        created_by_name: row.get("created_by_name"),
        contest_name: row.get("contest_name_snapshot"),
        status: row.get("status"),
        intended_status: row.get("intended_status"),
        version: row.get("version"),
        cancellation_queued: row.get("cancel_after_delivery"),
        delivery: row.get("delivery"),
        delivery_reason: row.get("delivery_reason"),
        created_at: row.get("created_at"),
        last_updated_at: row.get("last_updated_at"),
        by_whom: row.get("by_whom"),
    }
}

pub(crate) const SELECT_REQUEST: &str = "SELECT r.id, r.category_id, c.name AS category_name, c.color_hex, r.number, r.name, r.surname, r.univ, r.team, r.source, r.created_by_name, r.contest_name_snapshot, COALESCE(r.observed_status, r.status) AS status, r.status AS intended_status, r.version, r.cancel_after_delivery, COALESCE(o.state, 'delivered') AS delivery, CASE WHEN o.state = 'blocked' AND o.last_error ILIKE '%Status changed%' THEN 'sheet_status_changed' WHEN o.state = 'blocked' THEN 'sheets_write_blocked' END AS delivery_reason, to_char(r.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at, (extract(epoch from r.created_at)*1000)::bigint AS created_at_ms, to_char(r.row_updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS last_updated_at, r.last_updated_by AS by_whom FROM badge_requests r JOIN badge_categories c ON c.id = r.category_id LEFT JOIN badge_outbox o ON o.badge_request_id = r.id";

fn valid_filter(query: &ListQuery) -> Result<(), StatusCode> {
    if query
        .status
        .as_deref()
        .is_some_and(|value| !crate::badge_sheet_migration::TARGET_STATUSES.contains(&value))
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(())
}

async fn my_requests(
    State(pool): State<PgPool>,
    Path(sheet_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
    headers: HeaderMap,
) -> Result<Json<Vec<RequestView>>, StatusCode> {
    valid_filter(&query)?;
    let (installation_id, mut tx) = authorized(&pool, &headers, sheet_id).await?;
    let rows = sqlx::query(&format!("{SELECT_REQUEST} WHERE r.badge_sheet_id = $1 AND r.created_by = $2 AND ($3::text IS NULL OR COALESCE(r.observed_status, r.status) = $3) ORDER BY r.created_at DESC, r.id DESC"))
        .bind(sheet_id).bind(installation_id).bind(query.status)
        .fetch_all(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows.into_iter().map(view).collect()))
}

async fn all_requests(
    State(pool): State<PgPool>,
    Path(sheet_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
    headers: HeaderMap,
) -> Result<Json<Vec<RequestView>>, StatusCode> {
    valid_filter(&query)?;
    let (_, mut tx) = authorized(&pool, &headers, sheet_id).await?;
    let rows = sqlx::query(&format!("{SELECT_REQUEST} WHERE r.badge_sheet_id = $1 AND ($2::text IS NULL OR COALESCE(r.observed_status, r.status) = $2) ORDER BY r.created_at DESC, r.id DESC"))
        .bind(sheet_id).bind(query.status).fetch_all(&mut *tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows.into_iter().map(view).collect()))
}

async fn detail(
    State(pool): State<PgPool>,
    Path((sheet_id, request_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<RequestDetail>, StatusCode> {
    let (_, mut tx) = authorized(&pool, &headers, sheet_id).await?;
    let row = sqlx::query(&format!(
        "{SELECT_REQUEST} WHERE r.id = $1 AND r.badge_sheet_id = $2"
    ))
    .bind(request_id)
    .bind(sheet_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let history = sqlx::query("SELECT a.id, a.action, a.before_state, a.after_state, COALESCE(i.display_name || '#' || i.public_code, ad.username, CASE WHEN a.action = 'sheet_observed' THEN 'sheets' WHEN a.action = 'historical_import' THEN 'initial' END) AS actor, to_char(a.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at FROM badge_request_audit a LEFT JOIN registrar_installations i ON i.id = a.actor_installation_id LEFT JOIN admin_accounts ad ON ad.id = a.actor_admin_id WHERE a.badge_request_id = $1 ORDER BY a.created_at, a.id")
        .bind(request_id).fetch_all(&mut *tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_iter().map(|event| {
            let after_state: Value = event.get("after_state");
            HistoryEvent {
                id: event.get("id"),
                action: event.get("action"),
                status: after_state.get("status").and_then(Value::as_str).map(str::to_owned),
                actor: event.get("actor"),
                created_at: event.get("created_at"),
                before_state: event.get("before_state"),
                after_state,
            }
        }).collect();
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(RequestDetail {
        request: view(row),
        history,
    }))
}

fn next_status(
    current: &str,
    action: &str,
    is_author: bool,
    printer: bool,
) -> Option<&'static str> {
    if printer {
        let override_status = match action {
            "set_status_pending" => Some("Pending"),
            "set_status_accepted" => Some("Accepted"),
            "set_status_printed" => Some("Printed"),
            "set_status_sent_to_desk" => Some("Sent to desk"),
            "set_status_awaiting_pickup" => Some("Awaiting pickup"),
            "set_status_at_desk" => Some("At desk"),
            "set_status_handed_out" => Some("Handed out"),
            "set_status_rejected" => Some("Rejected"),
            "set_status_cancelled" => Some("Cancelled"),
            _ => None,
        };
        if let Some(target) = override_status {
            return (current != target).then_some(target);
        }
    }
    match (current, action) {
        ("Pending", "accept") if printer => Some("Accepted"),
        ("Pending" | "Accepted", "reject") if printer => Some("Rejected"),
        ("Pending" | "Accepted", "print_confirm") if printer => Some("Printed"),
        ("Printed" | "Awaiting pickup", "send_to_desk") if printer => Some("Sent to desk"),
        ("Printed" | "Sent to desk", "await_pickup") if printer => Some("Awaiting pickup"),
        ("Printed" | "Sent to desk" | "Awaiting pickup", "at_desk") => Some("At desk"),
        ("Printed" | "Sent to desk" | "Awaiting pickup" | "At desk", "hand_out") => {
            Some("Handed out")
        }
        ("Pending" | "Accepted", "cancel") if is_author || printer => Some("Cancelled"),
        (
            "Printed" | "Sent to desk" | "Awaiting pickup" | "At desk" | "Handed out" | "Rejected",
            "cancel",
        ) if printer => Some("Cancelled"),
        _ => None,
    }
}

async fn status_action(
    State(pool): State<PgPool>,
    Path((sheet_id, request_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(payload): Json<StatusAction>,
) -> Result<Json<RequestView>, StatusCode> {
    if payload.expected_version < 1
        || ![
            "accept",
            "reject",
            "cancel",
            "print_confirm",
            "send_to_desk",
            "await_pickup",
            "at_desk",
            "hand_out",
            "set_status_pending",
            "set_status_accepted",
            "set_status_printed",
            "set_status_sent_to_desk",
            "set_status_awaiting_pickup",
            "set_status_at_desk",
            "set_status_handed_out",
            "set_status_rejected",
            "set_status_cancelled",
        ]
        .contains(&payload.action.as_str())
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (installation_id, mut tx) = authorized(&pool, &headers, sheet_id).await?;
    let printer = is_printer(&mut tx, installation_id, sheet_id).await?;
    let current = sqlx::query("SELECT r.status, r.observed_status, r.version, r.created_by, r.cancel_after_delivery, o.desired_version, o.delivered_version, o.state FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.id = $1 AND r.badge_sheet_id = $2 FOR UPDATE OF r, o")
        .bind(request_id).bind(sheet_id).fetch_optional(&mut *tx).await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
    let previous = sqlx::query("SELECT badge_request_id, actor_installation_id, action, expected_version FROM badge_status_actions WHERE id = $1")
        .bind(payload.id).fetch_optional(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if let Some(previous) = previous {
        if previous.get::<Uuid, _>("badge_request_id") != request_id
            || previous.get::<Uuid, _>("actor_installation_id") != installation_id
            || previous.get::<String, _>("action") != payload.action
            || previous.get::<i64, _>("expected_version") != payload.expected_version
        {
            return Err(StatusCode::CONFLICT);
        }
    } else {
        let author: Option<Uuid> = current.get("created_by");
        if payload.action == "cancel" && author != Some(installation_id) && !printer {
            return Err(StatusCode::FORBIDDEN);
        }
        if !["cancel", "at_desk", "hand_out"].contains(&payload.action.as_str()) && !printer {
            return Err(StatusCode::FORBIDDEN);
        }
        let version: i64 = current.get("version");
        let desired_version: i64 = current.get("desired_version");
        let delivered_version: i64 = current.get("delivered_version");
        let state: String = current.get("state");
        if current.get::<bool, _>("cancel_after_delivery")
            || version != payload.expected_version
            || desired_version != delivered_version
            || state != "delivered"
        {
            return Err(StatusCode::CONFLICT);
        }
        let observed: Option<String> = current.get("observed_status");
        let observed = observed.ok_or(StatusCode::CONFLICT)?;
        let next = next_status(
            &observed,
            &payload.action,
            author == Some(installation_id),
            printer,
        )
        .ok_or(StatusCode::CONFLICT)?;
        let next_version = version + 1;
        sqlx::query(
            "UPDATE badge_requests SET status = $2, version = $3, last_updated_by = (SELECT display_name || '#' || public_code FROM registrar_installations WHERE id = $4), row_updated_at = now(), updated_at = now() WHERE id = $1",
        )
        .bind(request_id)
        .bind(next)
        .bind(next_version)
        .bind(installation_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        sqlx::query("UPDATE badge_outbox SET desired_status = $2, desired_version = $3, state = 'pending', attempts = 0, next_attempt_at = now(), last_error = NULL, updated_at = now() WHERE badge_request_id = $1")
            .bind(request_id).bind(next).bind(next_version).execute(&mut *tx).await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        sqlx::query("INSERT INTO badge_status_actions (id, badge_request_id, actor_installation_id, action, expected_version, resulting_version) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(payload.id).bind(request_id).bind(installation_id).bind(&payload.action)
            .bind(version).bind(next_version).execute(&mut *tx).await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, before_state, after_state) VALUES ($1,$2,'status_changed',$3,$4,$5)")
            .bind(Uuid::new_v4()).bind(request_id).bind(installation_id)
            .bind(serde_json::json!({"status":observed,"version":version}))
            .bind(serde_json::json!({"status":next,"version":next_version,"action_id":payload.id,"delivery":"pending"}))
            .execute(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    let row = sqlx::query(&format!("{SELECT_REQUEST} WHERE r.id = $1"))
        .bind(request_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(view(row)))
}

async fn create(
    State(pool): State<PgPool>,
    Path(sheet_id): Path<Uuid>,
    headers: HeaderMap,
    Json(payload): Json<CreateRequest>,
) -> Result<(StatusCode, Json<RequestView>), StatusCode> {
    let payload = payload.normalized()?;
    let (installation_id, mut tx) = authorized(&pool, &headers, sheet_id).await?;
    let request_hash = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(sheet_id, &payload))
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        )
    );
    let category: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM badge_categories WHERE id = $1 AND badge_sheet_id = $2")
            .bind(payload.category_id)
            .bind(sheet_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if category.is_none() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let inserted = sqlx::query("INSERT INTO badge_requests (id, badge_sheet_id, source, category_id, number, name, surname, univ, team, status, created_by, created_by_name, last_updated_by, request_hash) SELECT $1,$2,'manual',$3,$4,$5,$6,$7,$8,'Pending',$9,i.display_name || '#' || i.public_code,i.display_name || '#' || i.public_code,$10 FROM registrar_installations i WHERE i.id = $9 ON CONFLICT (id) DO NOTHING RETURNING id")
        .bind(payload.id).bind(sheet_id).bind(payload.category_id)
        .bind(&payload.number).bind(&payload.name).bind(&payload.surname)
        .bind(&payload.univ).bind(&payload.team).bind(installation_id).bind(&request_hash)
        .fetch_optional(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if inserted.is_some() {
        let after = serde_json::json!({"request_id":payload.id,"sheet_id":sheet_id,
            "category_id":payload.category_id,"number":payload.number,"name":payload.name,
            "surname":payload.surname,"univ":payload.univ,"team":payload.team,"status":"Pending"});
        sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, after_state) VALUES ($1,$2,'created',$3,$4)")
            .bind(Uuid::new_v4()).bind(payload.id).bind(installation_id).bind(after)
            .execute(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        sqlx::query("INSERT INTO badge_outbox (id, badge_request_id) VALUES ($1,$2)")
            .bind(Uuid::new_v4())
            .bind(payload.id)
            .execute(&mut *tx)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    } else {
        let existing =
            sqlx::query("SELECT request_hash, created_by FROM badge_requests WHERE id = $1")
                .bind(payload.id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if existing.get::<Option<String>, _>("request_hash").as_deref() != Some(&request_hash)
            || existing.get::<Option<Uuid>, _>("created_by") != Some(installation_id)
        {
            return Err(StatusCode::CONFLICT);
        }
    }
    let row = sqlx::query(&format!("{SELECT_REQUEST} WHERE r.id = $1"))
        .bind(payload.id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        if inserted.is_some() {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(view(row)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_action_transition_rules() {
        assert_eq!(
            next_status("Pending", "accept", false, true),
            Some("Accepted")
        );
        assert_eq!(
            next_status("Accepted", "reject", false, true),
            Some("Rejected")
        );
        assert_eq!(
            next_status("Pending", "print_confirm", false, true),
            Some("Printed")
        );
        assert_eq!(
            next_status("Pending", "cancel", true, false),
            Some("Cancelled")
        );
        assert_eq!(next_status("Printed", "cancel", true, false), None);
        for status in [
            "Pending",
            "Accepted",
            "Printed",
            "Sent to desk",
            "Awaiting pickup",
            "At desk",
            "Handed out",
            "Rejected",
        ] {
            assert_eq!(
                next_status(status, "cancel", false, true),
                Some("Cancelled")
            );
        }
        assert_eq!(
            next_status("Printed", "send_to_desk", false, true),
            Some("Sent to desk")
        );
        assert_eq!(
            next_status("Printed", "await_pickup", false, true),
            Some("Awaiting pickup")
        );
        assert_eq!(
            next_status("Sent to desk", "await_pickup", false, true),
            Some("Awaiting pickup")
        );
        assert_eq!(
            next_status("Awaiting pickup", "send_to_desk", false, true),
            Some("Sent to desk")
        );
        for route in ["Printed", "Sent to desk", "Awaiting pickup"] {
            assert_eq!(next_status(route, "at_desk", false, false), Some("At desk"));
            assert_eq!(
                next_status(route, "hand_out", false, false),
                Some("Handed out")
            );
        }
        assert_eq!(
            next_status("At desk", "hand_out", false, false),
            Some("Handed out")
        );
        assert_eq!(next_status("Handed out", "send_to_desk", false, true), None);
        assert_eq!(next_status("Cancelled", "cancel", false, true), None);
        assert_eq!(next_status("Pending", "accept", false, false), None);
        assert_eq!(next_status("Rejected", "print_confirm", false, true), None);
        let statuses = [
            "Pending",
            "Accepted",
            "Printed",
            "Sent to desk",
            "Awaiting pickup",
            "At desk",
            "Handed out",
            "Rejected",
            "Cancelled",
        ];
        let actions = [
            "set_status_pending",
            "set_status_accepted",
            "set_status_printed",
            "set_status_sent_to_desk",
            "set_status_awaiting_pickup",
            "set_status_at_desk",
            "set_status_handed_out",
            "set_status_rejected",
            "set_status_cancelled",
        ];
        for current in statuses {
            for (target, action) in statuses.into_iter().zip(actions) {
                assert_eq!(
                    next_status(current, action, false, true),
                    (current != target).then_some(target)
                );
                assert_eq!(next_status(current, action, false, false), None);
            }
        }
    }

    #[test]
    fn manual_request_requires_a_name_and_preserves_text_number() {
        let blank = CreateRequest {
            id: Uuid::new_v4(),
            category_id: Uuid::new_v4(),
            number: Some("007".into()),
            name: Some("  ".into()),
            surname: None,
            univ: None,
            team: None,
        };
        assert!(blank.normalized().is_err());
        let surname_only = CreateRequest {
            id: Uuid::new_v4(),
            category_id: Uuid::new_v4(),
            number: Some(" 007 ".into()),
            name: None,
            surname: Some(" Carter ".into()),
            univ: None,
            team: None,
        }
        .normalized()
        .unwrap();
        assert_eq!(surname_only.number.as_deref(), Some("007"));
        assert_eq!(surname_only.surname.as_deref(), Some("Carter"));
    }
}
