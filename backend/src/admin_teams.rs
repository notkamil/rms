//! Admin entry point for the existing versioned registration operations.
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    registration::{self, ConfirmRegistration, RegistrationResult},
    registration_conflicts::RegistrationSnapshot,
    registration_update::{self, UpdateRegistration},
};

#[derive(Deserialize)]
struct SaveTeam {
    operation_id: Uuid,
    before: RegistrationSnapshot,
    after: RegistrationSnapshot,
    #[serde(default)]
    organizer_comment_ack: bool,
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new().route(
        "/api/admin/contests/{contest_id}/teams/{team_id}/registration",
        post(save_team),
    )
}

async fn save_team(
    State(state): State<AuthState>,
    Path((contest_id, team_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(request): Json<SaveTeam>,
) -> Result<(StatusCode, Json<RegistrationResult>), StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    if request.before.version < 0
        || request.after.version != request.before.version + 1
        || request.after.source_revision != request.before.source_revision
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let result = if request.before.version == 0 {
        let command = ConfirmRegistration {
            operation_id: request.operation_id,
            installation_id: None,
            source_revision: request.before.source_revision,
            base_version: 0,
            organizer_comment_ack: request.organizer_comment_ack,
            participant_changes: request.after.participant_changes.clone(),
            free_comment: request.after.free_comment.clone(),
            received_materials: request.after.received_materials.clone(),
        };
        registration::confirm_as_admin(
            &state.pool,
            contest_id,
            team_id,
            &command,
            session.admin.id,
            request.before,
            request.after,
        )
        .await
    } else {
        let command = UpdateRegistration {
            operation_id: request.operation_id,
            installation_id: None,
            base_version: request.before.version,
            source_revision: Some(request.before.source_revision),
            participant_changes: request.after.participant_changes.clone(),
            free_comment: request.after.free_comment.clone(),
            received_materials: request.after.received_materials.clone(),
        };
        registration_update::update_as_admin(
            &state.pool,
            contest_id,
            team_id,
            &command,
            session.admin.id,
            request.before,
            request.after,
        )
        .await
    }
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let status = match result.outcome.as_str() {
        "accepted" => StatusCode::OK,
        "conflict" => StatusCode::CONFLICT,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    Ok((status, Json(result)))
}
