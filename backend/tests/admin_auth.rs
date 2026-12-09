use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use icpc_check_in_backend::{
    admin_auth::{AdminConfig, bootstrap_admin, issue_initial_setup_code},
    app_with_config, migrate,
};
use serde_json::{Value, json};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use tower::ServiceExt;

const ORIGIN: &str = "https://admin.example.test";

#[test]
fn admin_origin_rejects_untrusted_http_and_paths() {
    assert!(
        AdminConfig::from_origin(Some("https://admin.example.test".into()))
            .unwrap()
            .secure_cookie
    );
    assert!(
        !AdminConfig::from_origin(Some("http://127.0.0.1:5173".into()))
            .unwrap()
            .secure_cookie
    );
    assert!(AdminConfig::from_origin(Some("http://admin.example.test".into())).is_err());
    assert!(AdminConfig::from_origin(Some("https://admin.example.test/path".into())).is_err());
    assert!(AdminConfig::from_origin(Some("https://admin.example.test/?x=1".into())).is_err());
}

#[test]
fn managed_credentials_ignore_legacy_test_sheet_bindings() {
    let config = AdminConfig::from_origin(None)
        .unwrap()
        .with_test_sheets(
            Some("old-checkin".into()),
            Some("old-badges".into()),
            Some("old-key.json".into()),
        )
        .with_managed_credentials("managed-key.json".into());

    assert!(config.checkin_test_id.is_none());
    assert!(config.badges_test_id.is_none());
    assert_eq!(
        config.service_account_file.as_deref(),
        Some("managed-key.json")
    );
    assert_eq!(config.credential_store.as_deref(), Some("managed-key.json"));
    assert!(config.allow_unlisted_spreadsheets);
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn first_administrator_requires_a_fresh_one_use_setup_code() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    reset_admin_data(&pool).await;
    sqlx::query("DELETE FROM admin_initial_setup")
        .execute(&pool)
        .await
        .unwrap();
    let code = issue_initial_setup_code(&pool).await.unwrap();
    let stored: String = sqlx::query_scalar("SELECT token_hash FROM admin_initial_setup")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(stored, code);
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    assert_eq!(
        json_body(call(&app, "GET", "/api/admin/initial-setup", None, None, None).await).await["needs_setup"],
        true
    );
    let first =
        json!({"setup_code": "wrong", "username": "operator", "password": "long unique password"});
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/initial-setup",
            None,
            Some(ORIGIN),
            Some(first)
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    let valid =
        json!({"setup_code": code, "username": "operator", "password": "long unique password"});
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/initial-setup",
            None,
            None,
            Some(valid.clone())
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/initial-setup",
            None,
            Some(ORIGIN),
            Some(valid.clone())
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/initial-setup",
            None,
            Some(ORIGIN),
            Some(valid)
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        json_body(call(&app, "GET", "/api/admin/initial-setup", None, None, None).await).await["needs_setup"],
        false
    );
    assert!(issue_initial_setup_code(&pool).await.is_err());
    reset_admin_data(&pool).await;
    sqlx::query("DELETE FROM admin_initial_setup")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn admin_bootstrap_login_sessions_csrf_and_superadmin_protection() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    migrate(&pool).await.unwrap();
    reset_admin_data(&pool).await;

    assert!(bootstrap_admin(&pool, "root", "short").await.is_err());
    let root_id = bootstrap_admin(&pool, "root", "correct horse battery staple")
        .await
        .unwrap();
    assert!(
        bootstrap_admin(&pool, "other", "another strong password")
            .await
            .is_err()
    );
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM admin_accounts WHERE id = $1")
        .bind(root_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$"));
    assert!(!hash.contains("correct horse battery staple"));
    assert!(
        sqlx::query("UPDATE admin_accounts SET disabled_at = now() WHERE id = $1")
            .bind(root_id)
            .execute(&pool)
            .await
            .is_err()
    );

    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    let no_origin = app_with_config(pool.clone(), None, AdminConfig::from_origin(None).unwrap());
    assert_eq!(
        call(
            &no_origin,
            "POST",
            "/api/admin/login",
            None,
            Some(ORIGIN),
            Some(json!({"username":"root","password":"correct horse battery staple"}))
        )
        .await
        .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        call(&no_origin, "GET", "/api/admin/session", None, None, None)
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/login",
            None,
            None,
            Some(json!({"username":"root","password":"correct horse battery staple"}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/login",
            None,
            Some(ORIGIN),
            Some(json!({"username":"root","password":"wrong password"}))
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    let login = call(
        &app,
        "POST",
        "/api/admin/login",
        None,
        Some(ORIGIN),
        Some(json!({"username":"root","password":"correct horse battery staple"})),
    )
    .await;
    assert_eq!(login.status(), StatusCode::OK);
    let cookie = login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("Secure"));
    assert!(cookie.contains("SameSite=Strict"));
    let root_cookie = cookie.split(';').next().unwrap().to_owned();
    let root_body = json_body(login).await;
    let root_csrf = root_body["csrf_token"].as_str().unwrap().to_owned();
    assert_eq!(root_body["admin"]["id"], root_id.to_string());

    assert_eq!(
        call(&app, "GET", "/api/admin/accounts", None, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let session = call(
        &app,
        "GET",
        "/api/admin/session",
        Some(&root_cookie),
        None,
        None,
    )
    .await;
    assert_eq!(session.status(), StatusCode::OK);
    assert_eq!(json_body(session).await["csrf_token"], root_csrf);
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/accounts",
            Some(&root_cookie),
            Some(ORIGIN),
            Some(json!({"username":"alice","password":"alice long password"}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            "/api/admin/accounts",
            Some(&root_cookie),
            Some("https://wrong.example"),
            Some(&root_csrf),
            Some(json!({"username":"alice","password":"alice long password"}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            "/api/admin/accounts",
            Some(&root_cookie),
            Some(ORIGIN),
            Some("wrong-csrf"),
            Some(json!({"username":"alice","password":"alice long password"}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    let created = call_with_csrf(
        &app,
        "POST",
        "/api/admin/accounts",
        Some(&root_cookie),
        Some(ORIGIN),
        Some(&root_csrf),
        Some(json!({"username":"alice","password":"alice long password"})),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let alice_id = json_body(created).await["id"].as_str().unwrap().to_owned();
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            "/api/admin/accounts",
            Some(&root_cookie),
            Some(ORIGIN),
            Some(&root_csrf),
            Some(json!({"username":"alice","password":"another long password"}))
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    let alice_login = call(
        &app,
        "POST",
        "/api/admin/login",
        None,
        Some(ORIGIN),
        Some(json!({"username":"alice","password":"alice long password"})),
    )
    .await;
    assert_eq!(alice_login.status(), StatusCode::OK);
    let alice_cookie = alice_login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let alice_csrf = json_body(alice_login).await["csrf_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            &format!("/api/admin/accounts/{root_id}/password"),
            Some(&alice_cookie),
            Some(ORIGIN),
            Some(&alice_csrf),
            Some(json!({"password":"hostile long password"}))
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            &format!("/api/admin/accounts/{root_id}/disable"),
            Some(&alice_cookie),
            Some(ORIGIN),
            Some(&alice_csrf),
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            "/api/admin/accounts",
            Some(&alice_cookie),
            Some(ORIGIN),
            Some(&alice_csrf),
            Some(json!({"username":"bob","password":"bob strong password"}))
        )
        .await
        .status(),
        StatusCode::CREATED
    );

    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            &format!("/api/admin/accounts/{alice_id}/disable"),
            Some(&root_cookie),
            Some(ORIGIN),
            Some(&root_csrf),
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/admin/session",
            Some(&alice_cookie),
            None,
            None
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/login",
            None,
            Some(ORIGIN),
            Some(json!({"username":"alice","password":"alice long password"}))
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            &format!("/api/admin/accounts/{root_id}/password"),
            Some(&root_cookie),
            Some(ORIGIN),
            Some(&root_csrf),
            Some(json!({"password":"new root strong password"}))
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/admin/session",
            Some(&root_cookie),
            None,
            None
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/login",
            None,
            Some(ORIGIN),
            Some(json!({"username":"root","password":"correct horse battery staple"}))
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    let relogin = call(
        &app,
        "POST",
        "/api/admin/login",
        None,
        Some(ORIGIN),
        Some(json!({"username":"root","password":"new root strong password"})),
    )
    .await;
    assert_eq!(relogin.status(), StatusCode::OK);
    let new_cookie = relogin
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    sqlx::query("UPDATE admin_sessions SET expires_at = now() - interval '1 second' WHERE admin_id = $1 AND revoked_at IS NULL")
        .bind(root_id).execute(&pool).await.unwrap();
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/admin/session",
            Some(&new_cookie),
            None,
            None
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    let relogin = call(
        &app,
        "POST",
        "/api/admin/login",
        None,
        Some(ORIGIN),
        Some(json!({"username":"root","password":"new root strong password"})),
    )
    .await;
    let logout_cookie = relogin
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let logout_csrf = json_body(relogin).await["csrf_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        call_with_csrf(
            &app,
            "POST",
            "/api/admin/logout",
            Some(&logout_cookie),
            Some(ORIGIN),
            Some(&logout_csrf),
            None
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/admin/session",
            Some(&logout_cookie),
            None,
            None
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    let audit = sqlx::query("SELECT action FROM admin_account_audit ORDER BY created_at")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(audit.len(), 5);
    assert!(
        audit
            .iter()
            .any(|row| row.get::<String, _>("action") == "disabled")
    );
    reset_admin_data(&pool).await;
}

async fn reset_admin_data(pool: &PgPool) {
    sqlx::query("DELETE FROM admin_account_audit")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM admin_sessions")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM admin_accounts")
        .execute(pool)
        .await
        .unwrap();
}

type App = axum::Router;

async fn call(
    app: &App,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    body: Option<Value>,
) -> axum::response::Response {
    call_with_csrf(app, method, path, cookie, origin, None, body).await
}

async fn call_with_csrf(
    app: &App,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    csrf: Option<&str>,
    body: Option<Value>,
) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if let Some(origin) = origin {
        request = request.header(header::ORIGIN, origin);
    }
    if let Some(csrf) = csrf {
        request = request.header("x-csrf-token", csrf);
    }
    let payload = if let Some(body) = body {
        request = request.header(header::CONTENT_TYPE, "application/json");
        body.to_string()
    } else {
        String::new()
    };
    app.clone()
        .oneshot(request.body(Body::from(payload)).unwrap())
        .await
        .unwrap()
}

async fn json_body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
}
