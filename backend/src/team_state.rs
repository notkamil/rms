//! Read both the journal and the history that predates it. Only journal entries
//! advance the server sequence. Operational records are informational.
use std::collections::BTreeMap;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    installation_access,
};

#[derive(Clone, Serialize, sqlx::FromRow)]
pub struct HistoryEntry {
    #[serde(skip)]
    team_id: Uuid,
    pub id: String,
    pub sequence: Option<i64>,
    pub kind: String,
    pub source: String,
    pub operation_kind: Option<String>,
    pub actor_kind: String,
    pub actor_id: Option<Uuid>,
    pub actor_name: String,
    pub occurred_at_ms: i64,
    pub received_at_ms: i64,
    pub time_source: String,
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disqualification_id: Option<Uuid>,
    pub late: bool,
    pub outcome: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conflict_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    before_state: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after_state: Option<Value>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct TeamState {
    pub team_id: Uuid,
    pub registration_id: Option<Uuid>,
    pub registration_version: Option<i64>,
    #[sqlx(skip)]
    pub last_sequence: i64,
    #[sqlx(skip)]
    pub latest_admission: Option<HistoryEntry>,
    #[sqlx(skip)]
    pub active_disqualification: Option<HistoryEntry>,
    #[sqlx(skip)]
    pub history: Vec<HistoryEntry>,
    #[sqlx(skip)]
    pub has_violation: bool,
}

#[derive(Serialize)]
struct ContestStates {
    contest_id: Uuid,
    hall_admission_enabled: bool,
    teams: Vec<TeamState>,
}

#[derive(Serialize)]
struct Card {
    contest_id: Uuid,
    hall_admission_enabled: bool,
    #[serde(flatten)]
    team: TeamState,
}

pub fn phone_router(pool: PgPool) -> Router {
    Router::new()
        .route(
            "/api/contests/{contest_id}/team-states",
            get(phone_states).head(phone_activation),
        )
        .with_state(pool)
}

pub(crate) fn admin_router() -> Router<AuthState> {
    Router::new().route(
        "/api/admin/contests/{contest_id}/teams/{team_id}/state",
        get(admin_card),
    )
}

async fn begin(pool: &PgPool) -> Result<Transaction<'_, Postgres>, StatusCode> {
    // All parts of a card must come from the same database snapshot.
    let mut tx = pool.begin().await.map_err(internal)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    Ok(tx)
}

fn internal(_: sqlx::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn phone_read<'a>(
    pool: &'a PgPool,
    headers: &HeaderMap,
    contest: Uuid,
) -> Result<Transaction<'a, Postgres>, StatusCode> {
    let device = installation_access::authenticate(pool, headers).await?;
    let mut tx = begin(pool).await?;
    if !installation_access::has_contest_grant(&mut tx, device, contest)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(tx)
}

async fn enabled(tx: &mut Transaction<'_, Postgres>, contest: Uuid) -> Result<bool, StatusCode> {
    sqlx::query_scalar("SELECT hall_admission_enabled FROM contests WHERE id = $1")
        .bind(contest)
        .fetch_optional(&mut **tx)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)
}

async fn phone_activation(
    State(pool): State<PgPool>,
    Path(contest): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let mut tx = phone_read(&pool, &headers, contest).await?;
    let active = enabled(&mut tx, contest).await?;
    tx.commit().await.map_err(internal)?;
    Ok([
        ("cache-control", "no-store"),
        (
            "x-hall-admission-enabled",
            if active { "true" } else { "false" },
        ),
    ])
}

async fn phone_states(
    State(pool): State<PgPool>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    let mut tx = phone_read(&pool, &headers, contest_id).await?;
    let states = ContestStates {
        contest_id,
        hall_admission_enabled: enabled(&mut tx, contest_id).await?,
        teams: load(&mut tx, contest_id, None).await?,
    };
    tx.commit().await.map_err(internal)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(states)))
}

async fn admin_card(
    State(state): State<AuthState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let mut tx = begin(&state.pool).await?;
    let card = Card {
        contest_id,
        hall_admission_enabled: enabled(&mut tx, contest_id).await?,
        team: load(&mut tx, contest_id, Some(team_id))
            .await?
            .pop()
            .ok_or(StatusCode::NOT_FOUND)?,
    };
    tx.commit().await.map_err(internal)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(card)))
}

async fn load(
    tx: &mut Transaction<'_, Postgres>,
    contest_id: Uuid,
    team_id: Option<Uuid>,
) -> Result<Vec<TeamState>, StatusCode> {
    let mut teams: BTreeMap<_, _> = sqlx::query_as::<_, TeamState>(
        "SELECT t.id AS team_id, r.id AS registration_id, r.version AS registration_version
         FROM teams t LEFT JOIN registrations r ON r.team_id = t.id
         WHERE t.contest_id = $1 AND ($2::uuid IS NULL OR t.id = $2)",
    )
    .bind(contest_id)
    .bind(team_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(internal)?
    .into_iter()
    .map(|team| (team.team_id, team))
    .collect();
    let entries = sqlx::query_as::<_, HistoryEntry>(include_str!("team_history.sql"))
        .bind(contest_id)
        .bind(team_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(internal)?;
    for entry in entries {
        let team = teams
            .get_mut(&entry.team_id)
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
        if let Some(sequence) = entry.sequence {
            team.last_sequence = sequence;
            crate::team_replay::apply_decision(
                &mut team.active_disqualification,
                &mut team.latest_admission,
                &mut team.has_violation,
                &entry.kind,
                entry.late,
                entry.disqualification_id.is_some(),
                || entry.clone(),
            );
        }
        team.history.push(entry);
    }
    Ok(teams.into_values().collect())
}
