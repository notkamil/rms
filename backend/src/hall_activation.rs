use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::Serialize;
use uuid::Uuid;

use crate::admin_auth::{self, AuthState};

#[derive(Serialize)]
struct ActivationStatus {
    hall_admission_enabled: bool,
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/contests/{id}/hall-admission", get(status))
        .route(
            "/api/admin/contests/{id}/hall-admission/activate",
            post(activate),
        )
}

fn response(hall_admission_enabled: bool) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(ActivationStatus {
            hall_admission_enabled,
        }),
    )
}

async fn status(
    State(state): State<AuthState>,
    Path(contest): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let enabled = sqlx::query_scalar("SELECT hall_admission_enabled FROM contests WHERE id = $1")
        .bind(contest)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(response(enabled))
}

async fn activate(
    State(state): State<AuthState>,
    Path(contest): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    admin_auth::authorize_mutation(&state, &headers).await?;
    let changed = sqlx::query(
        "UPDATE contests SET hall_admission_enabled = TRUE, updated_at = now()
         WHERE id = $1 AND NOT hall_admission_enabled",
    )
    .bind(contest)
    .execute(&state.pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .rows_affected()
        != 0;
    if !changed {
        let already_enabled: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM contests WHERE id = $1 AND hall_admission_enabled)",
        )
        .bind(contest)
        .fetch_one(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        if !already_enabled {
            return Err(StatusCode::NOT_FOUND);
        }
    }
    Ok(response(true))
}
