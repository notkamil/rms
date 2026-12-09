//! Badge workspace for password-authenticated administrators.
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    badge_requests::{self, CreateRequest, RequestView},
    badge_sheet_migration::TARGET_STATUSES,
};

const PAGE_SIZE: usize = 50;

#[derive(Serialize)]
struct Sheet {
    id: Uuid,
    spreadsheet_id: String,
    sheet_gid: i64,
}

#[derive(Serialize)]
struct Overview {
    sheet: Option<Sheet>,
    total_requests: i64,
    pending_requests: i64,
    awaiting_pickup_requests: i64,
    blocked_deliveries: i64,
    pending_deliveries: i64,
    sending_deliveries: i64,
    last_successful_delivery_ms: Option<i64>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Cursor {
    before_ms: i64,
    before_id: Uuid,
}

#[derive(Deserialize)]
struct RequestQuery {
    status: Option<String>,
    search: Option<String>,
    before_ms: Option<i64>,
    before_id: Option<Uuid>,
}

#[derive(Serialize)]
struct RequestPage {
    requests: Vec<RequestView>,
    next_cursor: Option<Cursor>,
}

#[derive(Serialize)]
struct RequestEvent {
    id: Uuid,
    action: String,
    status: Option<String>,
    actor: Option<String>,
    created_at: String,
    before_state: Option<Value>,
    after_state: Value,
}

#[derive(Serialize)]
struct RequestDetail {
    #[serde(flatten)]
    request: RequestView,
    history: Vec<RequestEvent>,
}

#[derive(Deserialize)]
struct ChangeStatus {
    id: Uuid,
    expected_version: i64,
    status: String,
}

#[derive(Deserialize)]
struct HistoryQuery {
    before_ms: Option<i64>,
    before_id: Option<Uuid>,
}

#[derive(Serialize)]
struct HistoryItem {
    id: Uuid,
    source: String,
    action: String,
    actor_name: String,
    request_id: Option<Uuid>,
    before_state: Option<Value>,
    after_state: Option<Value>,
    created_at_ms: i64,
}

#[derive(Serialize)]
struct HistoryPage {
    events: Vec<HistoryItem>,
    next_cursor: Option<Cursor>,
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/badges/overview", get(overview))
        .route(
            "/api/admin/badges/requests",
            get(requests).post(create_request),
        )
        .route("/api/admin/badges/requests/{id}", get(request_detail))
        .route(
            "/api/admin/badges/requests/{id}/status",
            post(change_status),
        )
        .route("/api/admin/badges/history", get(history))
}

fn no_store() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers
}

async fn create_request(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(payload): Json<CreateRequest>,
) -> Result<(StatusCode, Json<RequestView>), StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    let payload = payload.normalized()?;
    let sheet = current_sheet(&state).await?.ok_or(StatusCode::NOT_FOUND)?;
    let request_hash = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(sheet.id, &payload))
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        )
    );
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let category: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM badge_categories WHERE id = $1 AND badge_sheet_id = $2")
            .bind(payload.category_id)
            .bind(sheet.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?;
    if category.is_none() {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let actor = format!("admin:{}", session.admin.username);
    let inserted = sqlx::query(
        "INSERT INTO badge_requests (id, badge_sheet_id, source, category_id, number, name, surname, univ, team, status, created_by_admin_id, created_by_name, last_updated_by, request_hash) \
         VALUES ($1,$2,'manual',$3,$4,$5,$6,$7,$8,'Pending',$9,$10,$10,$11) \
         ON CONFLICT (id) DO NOTHING RETURNING id",
    )
    .bind(payload.id)
    .bind(sheet.id)
    .bind(payload.category_id)
    .bind(&payload.number)
    .bind(&payload.name)
    .bind(&payload.surname)
    .bind(&payload.univ)
    .bind(&payload.team)
    .bind(session.admin.id)
    .bind(&actor)
    .bind(&request_hash)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    if inserted.is_some() {
        let after = serde_json::json!({"request_id": payload.id, "sheet_id": sheet.id,
            "category_id": payload.category_id, "number": payload.number, "name": payload.name,
            "surname": payload.surname, "univ": payload.univ, "team": payload.team,
            "status": "Pending"});
        sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_admin_id, after_state) VALUES ($1,$2,'created',$3,$4)")
            .bind(Uuid::new_v4()).bind(payload.id).bind(session.admin.id).bind(after)
            .execute(&mut *tx).await.map_err(internal)?;
        sqlx::query("INSERT INTO badge_outbox (id, badge_request_id) VALUES ($1,$2)")
            .bind(Uuid::new_v4())
            .bind(payload.id)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
    } else {
        let existing = sqlx::query(
            "SELECT badge_sheet_id, request_hash, created_by_admin_id FROM badge_requests WHERE id = $1",
        )
        .bind(payload.id)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
        if existing.get::<Uuid, _>("badge_sheet_id") != sheet.id
            || existing.get::<Option<String>, _>("request_hash").as_deref()
                != Some(request_hash.as_str())
            || existing.get::<Option<Uuid>, _>("created_by_admin_id") != Some(session.admin.id)
        {
            return Err(StatusCode::CONFLICT);
        }
    }
    let row = sqlx::query(&format!(
        "{} WHERE r.id = $1",
        badge_requests::SELECT_REQUEST
    ))
    .bind(payload.id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok((
        if inserted.is_some() {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(badge_requests::view(row)),
    ))
}

fn status_action_name(status: &str) -> Option<&'static str> {
    Some(match status {
        "Pending" => "set_status_pending",
        "Accepted" => "set_status_accepted",
        "Printed" => "set_status_printed",
        "Sent to desk" => "set_status_sent_to_desk",
        "Awaiting pickup" => "set_status_awaiting_pickup",
        "At desk" => "set_status_at_desk",
        "Handed out" => "set_status_handed_out",
        "Rejected" => "set_status_rejected",
        "Cancelled" => "set_status_cancelled",
        _ => return None,
    })
}

async fn change_status(
    State(state): State<AuthState>,
    Path(request_id): Path<Uuid>,
    headers: HeaderMap,
    Json(payload): Json<ChangeStatus>,
) -> Result<Json<RequestView>, StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    if payload.expected_version < 1 {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let action = status_action_name(&payload.status).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    let sheet = current_sheet(&state).await?.ok_or(StatusCode::NOT_FOUND)?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let current = sqlx::query(
        "SELECT r.status, r.observed_status, r.version, r.cancel_after_delivery, \
         o.desired_version, o.delivered_version, o.state FROM badge_requests r \
         JOIN badge_outbox o ON o.badge_request_id = r.id \
         WHERE r.id = $1 AND r.badge_sheet_id = $2 FOR UPDATE OF r, o",
    )
    .bind(request_id)
    .bind(sheet.id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let previous = sqlx::query("SELECT badge_request_id, actor_admin_id, action, expected_version FROM badge_status_actions WHERE id = $1")
        .bind(payload.id).fetch_optional(&mut *tx).await.map_err(internal)?;
    if let Some(previous) = previous {
        if previous.get::<Uuid, _>("badge_request_id") != request_id
            || previous.get::<Option<Uuid>, _>("actor_admin_id") != Some(session.admin.id)
            || previous.get::<String, _>("action") != action
            || previous.get::<i64, _>("expected_version") != payload.expected_version
        {
            return Err(StatusCode::CONFLICT);
        }
    } else {
        let version: i64 = current.get("version");
        let observed: Option<String> = current.get("observed_status");
        if current.get::<bool, _>("cancel_after_delivery")
            || version != payload.expected_version
            || current.get::<i64, _>("desired_version")
                != current.get::<i64, _>("delivered_version")
            || current.get::<String, _>("state") != "delivered"
            || observed.as_deref() == Some(payload.status.as_str())
            || observed.is_none()
        {
            return Err(StatusCode::CONFLICT);
        }
        let next_version = version + 1;
        let actor = format!("admin:{}", session.admin.username);
        sqlx::query("UPDATE badge_requests SET status = $2, version = $3, last_updated_by = $4, row_updated_at = now(), updated_at = now() WHERE id = $1")
            .bind(request_id).bind(&payload.status).bind(next_version).bind(&actor)
            .execute(&mut *tx).await.map_err(internal)?;
        sqlx::query("UPDATE badge_outbox SET desired_status = $2, desired_version = $3, state = 'pending', attempts = 0, next_attempt_at = now(), last_error = NULL, updated_at = now() WHERE badge_request_id = $1")
            .bind(request_id).bind(&payload.status).bind(next_version)
            .execute(&mut *tx).await.map_err(internal)?;
        sqlx::query("INSERT INTO badge_status_actions (id, badge_request_id, actor_admin_id, action, expected_version, resulting_version) VALUES ($1,$2,$3,$4,$5,$6)")
            .bind(payload.id).bind(request_id).bind(session.admin.id).bind(action)
            .bind(version).bind(next_version).execute(&mut *tx).await.map_err(internal)?;
        sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_admin_id, before_state, after_state) VALUES ($1,$2,'status_changed',$3,$4,$5)")
            .bind(Uuid::new_v4()).bind(request_id).bind(session.admin.id)
            .bind(serde_json::json!({"status": observed, "version": version}))
            .bind(serde_json::json!({"status": payload.status, "version": next_version,
                "action_id": payload.id, "delivery": "pending"}))
            .execute(&mut *tx).await.map_err(internal)?;
    }
    let row = sqlx::query(&format!(
        "{} WHERE r.id = $1",
        badge_requests::SELECT_REQUEST
    ))
    .bind(request_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(badge_requests::view(row)))
}

fn internal<T>(_: T) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn current_sheet(state: &AuthState) -> Result<Option<Sheet>, StatusCode> {
    let row = sqlx::query(
        "SELECT s.id, s.spreadsheet_id, s.sheet_gid FROM badge_sheets s \
         ORDER BY EXISTS (SELECT 1 FROM contests c WHERE c.badge_sheet_id = s.id) DESC, \
         s.last_checked_at DESC NULLS LAST, s.id DESC LIMIT 1",
    )
    .fetch_optional(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(row.map(|row| Sheet {
        id: row.get("id"),
        spreadsheet_id: row.get("spreadsheet_id"),
        sheet_gid: row.get("sheet_gid"),
    }))
}

fn cursor(before_ms: Option<i64>, before_id: Option<Uuid>) -> Result<Option<Cursor>, StatusCode> {
    if before_ms.is_some() != before_id.is_some() {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(before_ms
        .zip(before_id)
        .map(|(before_ms, before_id)| Cursor {
            before_ms,
            before_id,
        }))
}

async fn overview(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<Overview>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let sheet = current_sheet(&state).await?;
    let Some(ref active) = sheet else {
        return Ok((
            no_store(),
            Json(Overview {
                sheet: None,
                total_requests: 0,
                pending_requests: 0,
                awaiting_pickup_requests: 0,
                blocked_deliveries: 0,
                pending_deliveries: 0,
                sending_deliveries: 0,
                last_successful_delivery_ms: None,
            }),
        ));
    };
    let row = sqlx::query(
        "SELECT \
         (SELECT count(*) FROM badge_requests r WHERE r.badge_sheet_id = $1) AS total_requests, \
         (SELECT count(*) FROM badge_requests r WHERE r.badge_sheet_id = $1 AND COALESCE(r.observed_status, r.status) = 'Pending') AS pending_requests, \
         (SELECT count(*) FROM badge_requests r WHERE r.badge_sheet_id = $1 AND COALESCE(r.observed_status, r.status) = 'Awaiting pickup') AS awaiting_pickup_requests, \
         (SELECT count(*) FROM badge_outbox o JOIN badge_requests r ON r.id = o.badge_request_id WHERE r.badge_sheet_id = $1 AND o.state = 'blocked') AS blocked_deliveries, \
         (SELECT count(*) FROM badge_outbox o JOIN badge_requests r ON r.id = o.badge_request_id WHERE r.badge_sheet_id = $1 AND o.state = 'pending') AS pending_deliveries, \
         (SELECT count(*) FROM badge_outbox o JOIN badge_requests r ON r.id = o.badge_request_id WHERE r.badge_sheet_id = $1 AND o.state = 'inflight') AS sending_deliveries, \
         (SELECT (extract(epoch from max(o.last_delivered_at))*1000)::bigint FROM badge_outbox o JOIN badge_requests r ON r.id = o.badge_request_id WHERE r.badge_sheet_id = $1) AS last_successful_delivery_ms",
    )
    .bind(active.id)
    .fetch_one(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        no_store(),
        Json(Overview {
            sheet,
            total_requests: row.get("total_requests"),
            pending_requests: row.get("pending_requests"),
            awaiting_pickup_requests: row.get("awaiting_pickup_requests"),
            blocked_deliveries: row.get("blocked_deliveries"),
            pending_deliveries: row.get("pending_deliveries"),
            sending_deliveries: row.get("sending_deliveries"),
            last_successful_delivery_ms: row.get("last_successful_delivery_ms"),
        }),
    ))
}

async fn requests(
    State(state): State<AuthState>,
    Query(query): Query<RequestQuery>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<RequestPage>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    if query
        .status
        .as_deref()
        .is_some_and(|value| !TARGET_STATUSES.contains(&value))
        || query
            .search
            .as_ref()
            .is_some_and(|value| value.chars().count() > 128)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let cursor = cursor(query.before_ms, query.before_id)?;
    let Some(sheet) = current_sheet(&state).await? else {
        return Ok((
            no_store(),
            Json(RequestPage {
                requests: vec![],
                next_cursor: None,
            }),
        ));
    };
    let sql = format!(
        "{} WHERE r.badge_sheet_id = $1 \
         AND ($2::text IS NULL OR COALESCE(r.observed_status, r.status) = $2) \
         AND ($3::text IS NULL OR strpos(lower(concat_ws(' ', r.number, r.name, r.surname, r.univ, r.team, c.name)), lower($3)) > 0) \
         AND ($4::bigint IS NULL OR ((extract(epoch from r.created_at)*1000)::bigint, r.id) < ($4, $5)) \
         ORDER BY (extract(epoch from r.created_at)*1000)::bigint DESC, r.id DESC LIMIT $6",
        badge_requests::SELECT_REQUEST
    );
    let rows = sqlx::query(&sql)
        .bind(sheet.id)
        .bind(query.status)
        .bind(
            query
                .search
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty()),
        )
        .bind(cursor.as_ref().map(|value| value.before_ms))
        .bind(cursor.as_ref().map(|value| value.before_id))
        .bind((PAGE_SIZE + 1) as i64)
        .fetch_all(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let has_more = rows.len() > PAGE_SIZE;
    let pairs: Vec<_> = rows
        .into_iter()
        .take(PAGE_SIZE)
        .map(|row| {
            let created_at_ms: i64 = row.get("created_at_ms");
            (created_at_ms, badge_requests::view(row))
        })
        .collect();
    let next_cursor = if has_more {
        pairs.last().map(|(before_ms, item)| Cursor {
            before_ms: *before_ms,
            before_id: item.id,
        })
    } else {
        None
    };
    let requests = pairs.into_iter().map(|(_, item)| item).collect();
    Ok((
        no_store(),
        Json(RequestPage {
            requests,
            next_cursor,
        }),
    ))
}

async fn request_detail(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<RequestDetail>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let sheet = current_sheet(&state).await?.ok_or(StatusCode::NOT_FOUND)?;
    let sql = format!(
        "{} WHERE r.id = $1 AND r.badge_sheet_id = $2",
        badge_requests::SELECT_REQUEST
    );
    let row = sqlx::query(&sql)
        .bind(id)
        .bind(sheet.id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let history = sqlx::query(
        "SELECT a.id, a.action, a.before_state, a.after_state, \
         COALESCE(i.display_name || '#' || i.public_code, 'admin:' || ad.username, \
           CASE WHEN a.action = 'sheet_observed' THEN 'sheets' WHEN a.action = 'historical_import' THEN 'initial' END) AS actor, \
         to_char(a.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at \
         FROM badge_request_audit a \
         LEFT JOIN registrar_installations i ON i.id = a.actor_installation_id \
         LEFT JOIN admin_accounts ad ON ad.id = a.actor_admin_id \
         WHERE a.badge_request_id = $1 ORDER BY a.created_at, a.id",
    ).bind(id).fetch_all(&state.pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .into_iter().map(|event| {
            let after_state: Value = event.get("after_state");
            RequestEvent {
                id: event.get("id"), action: event.get("action"),
                status: after_state.get("status").and_then(Value::as_str).map(str::to_owned),
                actor: event.get("actor"), created_at: event.get("created_at"),
                before_state: event.get("before_state"), after_state,
            }
        }).collect();
    Ok((
        no_store(),
        Json(RequestDetail {
            request: badge_requests::view(row),
            history,
        }),
    ))
}

const HISTORY_SQL: &str = "SELECT id, source, action, actor_name, request_id, before_state, after_state, created_at_ms FROM ( \
    SELECT a.id, 'request'::text AS source, a.action, \
      COALESCE(i.display_name || '#' || i.public_code, 'admin:' || ad.username, \
        CASE WHEN a.action = 'sheet_observed' THEN 'sheets' WHEN a.action = 'historical_import' THEN 'initial' END, 'Unknown actor') AS actor_name, \
      a.badge_request_id AS request_id, a.before_state, a.after_state, \
      (extract(epoch from a.created_at)*1000)::bigint AS created_at_ms \
      FROM badge_request_audit a JOIN badge_requests r ON r.id = a.badge_request_id \
      LEFT JOIN registrar_installations i ON i.id = a.actor_installation_id \
      LEFT JOIN admin_accounts ad ON ad.id = a.actor_admin_id WHERE r.badge_sheet_id = $1 \
    UNION ALL SELECT a.id, 'catalog', 'categories_changed', 'admin:' || ad.username, NULL::uuid, \
      a.before_json, a.after_json, (extract(epoch from a.created_at)*1000)::bigint \
      FROM badge_catalog_audit a JOIN admin_accounts ad ON ad.id = a.actor_id WHERE a.badge_sheet_id = $1 \
    UNION ALL SELECT a.id, 'access', a.action, 'admin:' || ad.username, NULL::uuid, \
      NULL::jsonb, a.details, (extract(epoch from a.created_at)*1000)::bigint \
      FROM installation_access_audit a JOIN admin_accounts ad ON ad.id = a.admin_id \
      WHERE a.resource_kind = 'badges' AND a.resource_id = $1 \
    UNION ALL SELECT a.id, 'setup', a.action, 'admin:' || ad.username, NULL::uuid, \
      a.before_json, a.after_json, (extract(epoch from a.created_at)*1000)::bigint \
      FROM contest_config_audit a JOIN admin_accounts ad ON ad.id = a.actor_id \
      WHERE a.action IN ('badge_config', 'badge_link', 'badge_unlink') \
  ) events WHERE ($2::bigint IS NULL OR (created_at_ms, id) < ($2, $3)) \
  ORDER BY created_at_ms DESC, id DESC LIMIT $4";

async fn history(
    State(state): State<AuthState>,
    Query(query): Query<HistoryQuery>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<HistoryPage>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let cursor = cursor(query.before_ms, query.before_id)?;
    let Some(sheet) = current_sheet(&state).await? else {
        return Ok((
            no_store(),
            Json(HistoryPage {
                events: vec![],
                next_cursor: None,
            }),
        ));
    };
    let rows = sqlx::query(HISTORY_SQL)
        .bind(sheet.id)
        .bind(cursor.as_ref().map(|value| value.before_ms))
        .bind(cursor.as_ref().map(|value| value.before_id))
        .bind((PAGE_SIZE + 1) as i64)
        .fetch_all(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let has_more = rows.len() > PAGE_SIZE;
    let events: Vec<_> = rows
        .into_iter()
        .take(PAGE_SIZE)
        .map(|row| HistoryItem {
            id: row.get("id"),
            source: row.get("source"),
            action: row.get("action"),
            actor_name: row.get("actor_name"),
            request_id: row.get("request_id"),
            before_state: row.get("before_state"),
            after_state: row.get("after_state"),
            created_at_ms: row.get("created_at_ms"),
        })
        .collect();
    let next_cursor = if has_more {
        events.last().map(|item| Cursor {
            before_ms: item.created_at_ms,
            before_id: item.id,
        })
    } else {
        None
    };
    Ok((
        no_store(),
        Json(HistoryPage {
            events,
            next_cursor,
        }),
    ))
}
