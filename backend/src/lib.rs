pub mod admin_access;
pub mod admin_auth;
pub mod admin_badges;
pub mod admin_config;
pub mod admin_dashboard;
pub mod admin_google;
pub mod admin_teams;
pub mod badge_catalog;
pub mod badge_outbox;
pub mod badge_requests;
pub mod badge_sheet_migration;
pub mod change_feed;
pub mod checkin_conflicts;
pub mod checkin_outbox;
pub mod display_time;
pub mod event_export;
pub mod hall_activation;
pub mod import;
pub mod installation_access;
pub mod operation_intake;
pub mod ops_logging;
pub mod registration;
pub mod registration_conflicts;
pub mod registration_domain;
pub mod registration_snapshot;
pub mod registration_update;
pub mod replacement_badges;
pub mod sheets;
pub mod sheets_pacing;
pub mod team_actions;
pub mod team_events;
pub mod team_replay;
pub mod team_state;
pub mod team_store;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Clone)]
struct AppState {
    pool: PgPool,
    dev_token: Option<String>,
}

pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

pub fn app(pool: PgPool) -> Router {
    app_with_dev_token(pool, None)
}

pub fn app_with_dev_token(pool: PgPool, dev_token: Option<String>) -> Router {
    app_with_config(
        pool,
        dev_token,
        admin_auth::AdminConfig::from_origin(None).expect("empty admin origin is valid"),
    )
}

pub fn app_with_config(
    pool: PgPool,
    dev_token: Option<String>,
    admin_config: admin_auth::AdminConfig,
) -> Router {
    let admin_router = admin_auth::router(pool.clone(), admin_config);
    let installation_router = installation_access::router(pool.clone());
    let badge_router = badge_requests::router(pool.clone());
    let conflict_router = registration_conflicts::phone_router(pool.clone());
    let team_action_router = team_actions::phone_router(pool.clone());
    let team_state_router = team_state::phone_router(pool.clone());
    Router::new()
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route(
            "/api/dev/contests/{contest_id}/snapshot",
            get(contest_snapshot),
        )
        .route(
            "/api/dev/contests/{contest_id}/teams/{team_id}/registrations",
            post(confirm_registration),
        )
        .route(
            "/api/dev/contests/{contest_id}/teams/{team_id}/registrations/edit",
            post(edit_registration),
        )
        .route(
            "/api/dev/contests/{contest_id}/teams/{team_id}/registrations/materials",
            post(receive_materials),
        )
        .route(
            "/api/dev/contests/{contest_id}/teams/{team_id}/registrations/materials/update",
            post(update_materials),
        )
        .route(
            "/api/dev/contests/{contest_id}/teams/{team_id}/registrations/comment",
            post(update_comment),
        )
        .with_state(AppState { pool, dev_token })
        .merge(admin_router)
        .merge(installation_router)
        .merge(conflict_router)
        .merge(team_action_router)
        .merge(team_state_router)
        .merge(badge_router)
}

async fn live() -> StatusCode {
    StatusCode::OK
}

async fn ready(State(state): State<AppState>) -> StatusCode {
    match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.pool)
        .await
    {
        Ok(1) => StatusCode::OK,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn contest_snapshot(
    State(state): State<AppState>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<Json<team_store::ContestSnapshot>, StatusCode> {
    authorize_dev(&state, &headers)?;
    match team_store::snapshot(&state.pool, contest_id).await {
        Ok(Some(snapshot)) => Ok(Json(snapshot)),
        Ok(None) => Err(StatusCode::NOT_FOUND),
        Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

fn authorize_dev(state: &AppState, headers: &HeaderMap) -> Result<(), StatusCode> {
    let Some(expected) = state.dev_token.as_deref() else {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    };
    let auth = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if auth != Some(format!("Bearer {expected}").as_str()) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

async fn confirm_registration(
    State(state): State<AppState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<registration::ConfirmRegistration>,
) -> Result<(StatusCode, Json<registration::RegistrationResult>), StatusCode> {
    authorize_dev(&state, &headers)?;
    let result = registration::confirm(&state.pool, contest_id, team_id, &request)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let status = match result.outcome.as_str() {
        "accepted" => StatusCode::OK,
        "conflict" => StatusCode::CONFLICT,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    Ok((status, Json(result)))
}

async fn edit_registration(
    State(state): State<AppState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<registration_update::UpdateRegistration>,
) -> Result<(StatusCode, Json<registration::RegistrationResult>), StatusCode> {
    authorize_dev(&state, &headers)?;
    let result = registration_update::update(
        &state.pool,
        contest_id,
        team_id,
        registration_update::UpdateKind::Edit,
        &request,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((operation_status(&result), Json(result)))
}

async fn receive_materials(
    State(state): State<AppState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<registration_update::UpdateRegistration>,
) -> Result<(StatusCode, Json<registration::RegistrationResult>), StatusCode> {
    authorize_dev(&state, &headers)?;
    let result = registration_update::update(
        &state.pool,
        contest_id,
        team_id,
        registration_update::UpdateKind::ReceiveMaterials,
        &request,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((operation_status(&result), Json(result)))
}

async fn update_materials(
    State(state): State<AppState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<registration_update::UpdateRegistration>,
) -> Result<(StatusCode, Json<registration::RegistrationResult>), StatusCode> {
    authorize_dev(&state, &headers)?;
    let result = registration_update::update(
        &state.pool,
        contest_id,
        team_id,
        registration_update::UpdateKind::SetMaterials,
        &request,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((operation_status(&result), Json(result)))
}

async fn update_comment(
    State(state): State<AppState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<registration_update::UpdateRegistration>,
) -> Result<(StatusCode, Json<registration::RegistrationResult>), StatusCode> {
    authorize_dev(&state, &headers)?;
    let result = registration_update::update(
        &state.pool,
        contest_id,
        team_id,
        registration_update::UpdateKind::EditComment,
        &request,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((operation_status(&result), Json(result)))
}

fn operation_status(result: &registration::RegistrationResult) -> StatusCode {
    match result.outcome.as_str() {
        "accepted" => StatusCode::OK,
        "conflict" => StatusCode::CONFLICT,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    }
}
