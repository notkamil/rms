use std::{fs, io::Write, path::Path};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    routing::get,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    sheets,
};

#[derive(Serialize)]
struct CredentialStatus {
    upload_available: bool,
    configured: bool,
    service_account_email: Option<String>,
}

#[derive(Deserialize)]
struct CredentialUpload {
    json: String,
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/google-credential", get(status).post(upload))
        .layer(DefaultBodyLimit::max(80 * 1024))
}

async fn status(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<CredentialStatus>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let account = state
        .config
        .service_account_file
        .as_deref()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|json| sheets::validate_service_account_json(&json).ok());
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        response_headers,
        Json(CredentialStatus {
            upload_available: state.config.credential_store.is_some(),
            configured: account.is_some(),
            service_account_email: account,
        }),
    ))
}

async fn upload(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(payload): Json<CredentialUpload>,
) -> Result<(HeaderMap, Json<CredentialStatus>), StatusCode> {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    if !session.admin.is_superadmin {
        return Err(StatusCode::FORBIDDEN);
    }
    let target = state
        .config
        .credential_store
        .as_deref()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    if payload.json.len() > 64 * 1024 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let email = sheets::validate_service_account_json(&payload.json)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let target_path = Path::new(target);
    if !target_path.is_absolute() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let parent = target_path
        .parent()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let parent = parent
        .canonicalize()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let file_name = target_path
        .file_name()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let target_path = parent.join(file_name);
    let temporary = parent.join(format!(".google-credential-{}.tmp", Uuid::new_v4()));
    let write_result = (|| -> Result<(), std::io::Error> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        file.write_all(payload.json.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, &target_path)?;
        fs::File::open(&parent)?.sync_all()?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temporary);
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    sqlx::query("INSERT INTO google_credential_events (id, actor_id, service_account_email) VALUES ($1, $2, $3)")
        .bind(Uuid::new_v4()).bind(session.admin.id).bind(&email)
        .execute(&mut *tx).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        response_headers,
        Json(CredentialStatus {
            upload_available: true,
            configured: true,
            service_account_email: Some(email),
        }),
    ))
}
