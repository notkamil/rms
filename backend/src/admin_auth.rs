use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString, rand_core::OsRng},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use uuid::Uuid;

const COOKIE_NAME: &str = "icpc_admin_session";
const SESSION_SECONDS: i64 = 8 * 60 * 60;

#[derive(Clone)]
pub struct AdminConfig {
    pub origin: Option<String>,
    pub secure_cookie: bool,
    pub checkin_test_id: Option<String>,
    pub badges_test_id: Option<String>,
    pub service_account_file: Option<String>,
    pub credential_store: Option<String>,
    pub allow_unlisted_spreadsheets: bool,
}

impl AdminConfig {
    pub fn from_origin(origin: Option<String>) -> Result<Self, &'static str> {
        let Some(value) = origin.as_deref() else {
            return Ok(Self {
                origin: None,
                secure_cookie: true,
                checkin_test_id: None,
                badges_test_id: None,
                service_account_file: None,
                credential_store: None,
                allow_unlisted_spreadsheets: false,
            });
        };
        let url =
            reqwest::Url::parse(value).map_err(|_| "ADMIN_ORIGIN must be an http(s) origin")?;
        if url.origin().ascii_serialization() != value {
            return Err("ADMIN_ORIGIN must contain only the scheme, host, and optional port");
        }
        let secure_cookie = url.scheme() == "https";
        if !secure_cookie
            && (url.scheme() != "http"
                || !matches!(url.host_str(), Some("127.0.0.1" | "localhost")))
        {
            return Err("HTTP admin origin is only allowed on loopback");
        }
        Ok(Self {
            origin,
            secure_cookie,
            checkin_test_id: None,
            badges_test_id: None,
            service_account_file: None,
            credential_store: None,
            allow_unlisted_spreadsheets: false,
        })
    }

    pub fn with_test_sheets(
        mut self,
        checkin_id: Option<String>,
        badges_id: Option<String>,
        credential_path: Option<String>,
    ) -> Self {
        self.checkin_test_id = checkin_id;
        self.badges_test_id = badges_id;
        self.service_account_file = credential_path;
        self
    }

    pub fn with_managed_credentials(mut self, path: String) -> Self {
        // Managed bindings come from PostgreSQL, even if a parent shell still
        // exports legacy development spreadsheet IDs.
        self.checkin_test_id = None;
        self.badges_test_id = None;
        self.service_account_file = Some(path.clone());
        self.credential_store = Some(path);
        self.allow_unlisted_spreadsheets = true;
        self
    }
}

#[derive(Clone)]
pub(crate) struct AuthState {
    pub(crate) pool: PgPool,
    pub(crate) config: AdminConfig,
}

#[derive(Debug, Clone, Serialize)]
pub struct AdminView {
    pub id: Uuid,
    pub username: String,
    pub is_superadmin: bool,
    pub disabled: bool,
}

#[derive(Deserialize)]
struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct SessionResponse {
    admin: AdminView,
    csrf_token: String,
}

#[derive(Deserialize)]
struct NewAccount {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct NewPassword {
    password: String,
}

#[derive(Serialize)]
struct SetupStatus {
    needs_setup: bool,
}

#[derive(Deserialize)]
struct InitialSetupRequest {
    setup_code: String,
    username: String,
    password: String,
}

pub(crate) struct Session {
    id: Uuid,
    pub(crate) admin: AdminView,
    csrf_token: String,
}

pub fn router(pool: PgPool, config: AdminConfig) -> Router {
    Router::new()
        .route(
            "/api/admin/initial-setup",
            get(initial_setup_status).post(initial_setup),
        )
        .route("/api/admin/login", post(login))
        .route("/api/admin/session", get(current_session))
        .route("/api/admin/logout", post(logout))
        .route(
            "/api/admin/accounts",
            get(list_accounts).post(create_account),
        )
        .route("/api/admin/accounts/{id}/password", post(change_password))
        .route("/api/admin/accounts/{id}/disable", post(disable_account))
        .merge(crate::admin_config::router())
        .merge(crate::admin_google::router())
        .merge(crate::admin_badges::router())
        .merge(crate::admin_access::router())
        .merge(crate::admin_dashboard::router())
        .merge(crate::admin_teams::router())
        .merge(crate::event_export::router())
        .merge(crate::hall_activation::router())
        .merge(crate::team_actions::admin_router())
        .merge(crate::team_state::admin_router())
        .merge(crate::registration_conflicts::admin_router())
        .merge(crate::checkin_conflicts::router())
        .merge(crate::display_time::router())
        .merge(crate::badge_catalog::router())
        .with_state(AuthState { pool, config })
}

pub async fn bootstrap_admin(
    pool: &PgPool,
    username: &str,
    password: &str,
) -> Result<Uuid, Box<dyn std::error::Error + Send + Sync>> {
    let username = validated_username(username).map_err(|_| "invalid bootstrap username")?;
    validate_password(password).map_err(|_| "invalid bootstrap password")?;
    let existing: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM admin_accounts WHERE is_superadmin)")
            .fetch_one(pool)
            .await?;
    if existing {
        return Err("superadmin already exists; bootstrap will not replace it".into());
    }
    let hash = hash_password(password.to_owned())
        .await
        .map_err(|_| "password hashing failed")?;
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1, $2, $3, TRUE)")
        .bind(id)
        .bind(username)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO admin_account_audit (id, actor_id, target_id, action) VALUES ($1, NULL, $2, 'bootstrap')")
        .bind(Uuid::new_v4())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// Print this value once to the deployment operator. Only its digest is stored.
pub async fn issue_initial_setup_code(
    pool: &PgPool,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let code = random_token();
    let mut tx = pool.begin().await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM admin_accounts WHERE is_superadmin)")
            .fetch_one(&mut *tx)
            .await?;
    if exists {
        return Err("superadmin already exists".into());
    }
    sqlx::query("INSERT INTO admin_initial_setup (singleton, token_hash, expires_at, consumed_at) VALUES (TRUE, $1, now() + interval '1 hour', NULL) ON CONFLICT (singleton) DO UPDATE SET token_hash = EXCLUDED.token_hash, expires_at = EXCLUDED.expires_at, consumed_at = NULL")
        .bind(token_hash(&code)).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(code)
}

async fn initial_setup_status(
    State(state): State<AuthState>,
) -> Result<(HeaderMap, Json<SetupStatus>), StatusCode> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM admin_accounts WHERE is_superadmin)")
            .fetch_one(&state.pool)
            .await
            .map_err(internal)?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        headers,
        Json(SetupStatus {
            needs_setup: !exists,
        }),
    ))
}

async fn initial_setup(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<InitialSetupRequest>,
) -> Result<StatusCode, StatusCode> {
    check_origin(&state, &headers)?;
    let username = validated_username(&request.username)?;
    validate_password(&request.password)?;
    let hash = hash_password(request.password).await.map_err(internal)?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let row = sqlx::query("SELECT token_hash, expires_at > now() AS valid, consumed_at IS NOT NULL AS consumed FROM admin_initial_setup WHERE singleton FOR UPDATE")
        .fetch_optional(&mut *tx).await.map_err(internal)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let expected: String = row.get("token_hash");
    let provided = token_hash(&request.setup_code);
    if !row.get::<bool, _>("valid")
        || row.get::<bool, _>("consumed")
        || !constant_time_eq(expected.as_bytes(), provided.as_bytes())
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let existing: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM admin_accounts WHERE is_superadmin)")
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
    if existing {
        return Err(StatusCode::CONFLICT);
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1, $2, $3, TRUE)")
        .bind(id).bind(username).bind(hash).execute(&mut *tx).await.map_err(|_| StatusCode::CONFLICT)?;
    record_audit(&mut tx, None, id, "bootstrap").await?;
    sqlx::query("UPDATE admin_initial_setup SET consumed_at = now() WHERE singleton")
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::CREATED)
}

async fn login(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<LoginRequest>,
) -> Result<(HeaderMap, Json<SessionResponse>), StatusCode> {
    check_origin(&state, &headers)?;
    let username = validated_username(&request.username).map_err(|_| StatusCode::UNAUTHORIZED)?;
    let row = sqlx::query("SELECT id, username, password_hash, is_superadmin, disabled_at IS NOT NULL AS disabled FROM admin_accounts WHERE lower(username) = $1")
        .bind(username)
        .fetch_optional(&state.pool)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let hash: String = row.get("password_hash");
    if row.get::<bool, _>("disabled")
        || !verify_password(request.password, hash)
            .await
            .map_err(internal)?
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let admin = admin_from_row(&row);
    let token = random_token();
    let csrf_token = random_token();
    sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1, $2, $3, $4, now() + ($5 * interval '1 second'))")
        .bind(Uuid::new_v4())
        .bind(admin.id)
        .bind(token_hash(&token))
        .bind(&csrf_token)
        .bind(SESSION_SECONDS)
        .execute(&state.pool)
        .await
        .map_err(internal)?;
    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        header::SET_COOKIE,
        cookie_header(&token, state.config.secure_cookie)?,
    );
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        response_headers,
        Json(SessionResponse { admin, csrf_token }),
    ))
}

async fn current_session(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<SessionResponse>), StatusCode> {
    let session = authenticate(&state, &headers).await?;
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok((
        response_headers,
        Json(SessionResponse {
            admin: session.admin,
            csrf_token: session.csrf_token,
        }),
    ))
}

async fn logout(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<(HeaderMap, StatusCode), StatusCode> {
    let session = authorize_mutation(&state, &headers).await?;
    sqlx::query("UPDATE admin_sessions SET revoked_at = now() WHERE id = $1")
        .bind(session.id)
        .execute(&state.pool)
        .await
        .map_err(internal)?;
    let mut response_headers = HeaderMap::new();
    let expired = format!(
        "{COOKIE_NAME}=; HttpOnly; SameSite=Strict; Path=/api/admin; Max-Age=0{}",
        if state.config.secure_cookie {
            "; Secure"
        } else {
            ""
        }
    );
    response_headers.insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&expired).map_err(internal)?,
    );
    Ok((response_headers, StatusCode::NO_CONTENT))
}

async fn list_accounts(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<Vec<AdminView>>, StatusCode> {
    authenticate(&state, &headers).await?;
    let rows = sqlx::query("SELECT id, username, is_superadmin, disabled_at IS NOT NULL AS disabled FROM admin_accounts ORDER BY username")
        .fetch_all(&state.pool)
        .await
        .map_err(internal)?;
    Ok(Json(rows.iter().map(admin_from_row).collect()))
}

async fn create_account(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<NewAccount>,
) -> Result<(StatusCode, Json<AdminView>), StatusCode> {
    let session = authorize_mutation(&state, &headers).await?;
    let username = validated_username(&request.username)?;
    validate_password(&request.password)?;
    let hash = hash_password(request.password).await.map_err(internal)?;
    let id = Uuid::new_v4();
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let inserted = sqlx::query("INSERT INTO admin_accounts (id, username, password_hash) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(id)
        .bind(&username)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    if inserted.rows_affected() == 0 {
        return Err(StatusCode::CONFLICT);
    }
    record_audit(&mut tx, Some(session.admin.id), id, "created").await?;
    tx.commit().await.map_err(internal)?;
    Ok((
        StatusCode::CREATED,
        Json(AdminView {
            id,
            username,
            is_superadmin: false,
            disabled: false,
        }),
    ))
}

async fn change_password(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
    Json(request): Json<NewPassword>,
) -> Result<StatusCode, StatusCode> {
    let session = authorize_mutation(&state, &headers).await?;
    validate_password(&request.password)?;
    let hash = hash_password(request.password).await.map_err(internal)?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let target = sqlx::query("SELECT is_superadmin, disabled_at IS NOT NULL AS disabled FROM admin_accounts WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if target.get::<bool, _>("is_superadmin") && session.admin.id != id {
        return Err(StatusCode::FORBIDDEN);
    }
    if target.get::<bool, _>("disabled") {
        return Err(StatusCode::CONFLICT);
    }
    sqlx::query("UPDATE admin_accounts SET password_hash = $2 WHERE id = $1")
        .bind(id)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    sqlx::query(
        "UPDATE admin_sessions SET revoked_at = now() WHERE admin_id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    record_audit(&mut tx, Some(session.admin.id), id, "password_changed").await?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn disable_account(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<StatusCode, StatusCode> {
    let session = authorize_mutation(&state, &headers).await?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let target = sqlx::query("SELECT is_superadmin, disabled_at IS NOT NULL AS disabled FROM admin_accounts WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if target.get::<bool, _>("is_superadmin") {
        return Err(StatusCode::FORBIDDEN);
    }
    if target.get::<bool, _>("disabled") {
        return Err(StatusCode::CONFLICT);
    }
    sqlx::query("UPDATE admin_accounts SET disabled_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    sqlx::query(
        "UPDATE admin_sessions SET revoked_at = now() WHERE admin_id = $1 AND revoked_at IS NULL",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    record_audit(&mut tx, Some(session.admin.id), id, "disabled").await?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn record_audit(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor_id: Option<Uuid>,
    target_id: Uuid,
    action: &str,
) -> Result<(), StatusCode> {
    sqlx::query(
        "INSERT INTO admin_account_audit (id, actor_id, target_id, action) VALUES ($1, $2, $3, $4)",
    )
    .bind(Uuid::new_v4())
    .bind(actor_id)
    .bind(target_id)
    .bind(action)
    .execute(&mut **tx)
    .await
    .map_err(internal)?;
    Ok(())
}

pub(crate) async fn authorize_mutation(
    state: &AuthState,
    headers: &HeaderMap,
) -> Result<Session, StatusCode> {
    check_origin(state, headers)?;
    let session = authenticate(state, headers).await?;
    let supplied = headers
        .get("x-csrf-token")
        .and_then(|header| header.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    if !constant_time_eq(supplied.as_bytes(), session.csrf_token.as_bytes()) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(session)
}

fn check_origin(state: &AuthState, headers: &HeaderMap) -> Result<(), StatusCode> {
    let expected = state
        .config
        .origin
        .as_deref()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let actual = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok());
    if actual != Some(expected) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

pub(crate) async fn authenticate(
    state: &AuthState,
    headers: &HeaderMap,
) -> Result<Session, StatusCode> {
    if state.config.origin.is_none() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let token = cookie_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    let row = sqlx::query("SELECT s.id AS session_id, s.csrf_token, a.id, a.username, a.is_superadmin, a.disabled_at IS NOT NULL AS disabled FROM admin_sessions s JOIN admin_accounts a ON a.id = s.admin_id WHERE s.token_hash = $1 AND s.revoked_at IS NULL AND s.expires_at > now() AND a.disabled_at IS NULL")
        .bind(token_hash(token))
        .fetch_optional(&state.pool)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(Session {
        id: row.get("session_id"),
        admin: admin_from_row(&row),
        csrf_token: row.get("csrf_token"),
    })
}

fn admin_from_row(row: &sqlx::postgres::PgRow) -> AdminView {
    AdminView {
        id: row.get("id"),
        username: row.get("username"),
        is_superadmin: row.get("is_superadmin"),
        disabled: row.get("disabled"),
    }
}

fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|part| part.trim().strip_prefix(&format!("{COOKIE_NAME}=")))
        .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn cookie_header(token: &str, secure: bool) -> Result<HeaderValue, StatusCode> {
    let value = format!(
        "{COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/api/admin; Max-Age={SESSION_SECONDS}{}",
        if secure { "; Secure" } else { "" }
    );
    HeaderValue::from_str(&value).map_err(internal)
}

fn random_token() -> String {
    use argon2::password_hash::rand_core::RngCore;
    let mut bytes = [0_u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn token_hash(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0_u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

fn validated_username(value: &str) -> Result<String, StatusCode> {
    let username = value.trim().to_ascii_lowercase();
    if (3..=64).contains(&username.len())
        && username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        Ok(username)
    } else {
        Err(StatusCode::UNPROCESSABLE_ENTITY)
    }
}

fn validate_password(value: &str) -> Result<(), StatusCode> {
    if (12..=1024).contains(&value.len()) {
        Ok(())
    } else {
        Err(StatusCode::UNPROCESSABLE_ENTITY)
    }
}

pub(crate) async fn hash_password(password: String) -> Result<String, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|hash| hash.to_string())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(internal)?
}

pub(crate) async fn verify_password(password: String, hash: String) -> Result<bool, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let parsed = PasswordHash::new(&hash).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
    .map_err(internal)?
}

fn internal<T>(_: T) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}
