use std::borrow::Cow;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{admin_auth::AdminConfig, app_with_config, migrate};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";
const CSRF: &str = "test-csrf";

async fn disposable_database() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let schema = format!("hall_activation_{}", Uuid::new_v4().simple());
    let pool = PgPoolOptions::new()
        .after_connect({
            let schema = schema.clone();
            move |conn, _| {
                let settings = format!("SET search_path TO {schema}");
                Box::pin(async move { conn.execute(settings.as_str()).await.map(|_| ()) })
            }
        })
        .connect(&url)
        .await
        .unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(name.ends_with("_test"));
    pool.execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .unwrap();
    pool
}

async fn add_contest(pool: &PgPool) -> Uuid {
    let contest = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Test contest')")
        .bind(contest)
        .execute(pool)
        .await
        .unwrap();
    contest
}

async fn admin_cookie(pool: &PgPool) -> String {
    let actor = Uuid::new_v4();
    let token = Uuid::new_v4().simple().to_string().repeat(2);
    sqlx::query(
        "INSERT INTO admin_accounts (id, username, password_hash, is_superadmin)
         VALUES ($1, $2, 'unused-test-hash', FALSE)",
    )
    .bind(actor)
    .bind(format!("admin_{}", actor.simple()))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '1 hour')",
    )
    .bind(Uuid::new_v4())
    .bind(actor)
    .bind(format!("{:x}", Sha256::digest(token.as_bytes())))
    .bind(CSRF)
    .execute(pool)
    .await
    .unwrap();
    format!("icpc_admin_session={token}")
}

async fn request(app: &Router, request: Request<Body>, expected: StatusCode) -> Option<Value> {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 16_384).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&body));
    status
        .is_success()
        .then(|| serde_json::from_slice(&body).unwrap())
}

fn status_path(contest: Uuid) -> String {
    format!("/api/admin/contests/{contest}/hall-admission")
}

async fn status(app: &Router, contest: Uuid, cookie: &str) -> Value {
    request(
        app,
        Request::get(status_path(contest))
            .header("Cookie", cookie)
            .body(Body::empty())
            .unwrap(),
        StatusCode::OK,
    )
    .await
    .unwrap()
}

fn activate(contest: Uuid) -> axum::http::request::Builder {
    Request::post(format!("{}/activate", status_path(contest))).header("Origin", ORIGIN)
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn activation_defaults_off_and_requires_an_admin_with_csrf() {
    let pool = disposable_database().await;
    // This database first represents a deployment that predates activation.
    let mut legacy = sqlx::migrate!();
    legacy.migrations = Cow::Owned(
        legacy
            .iter()
            .take_while(|migration| migration.version < 20261211000005)
            .cloned()
            .collect(),
    );
    legacy.run(&pool).await.unwrap();
    let existing = add_contest(&pool).await;
    migrate(&pool).await.unwrap();
    let new = add_contest(&pool).await;
    let cookie = admin_cookie(&pool).await;
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    assert_eq!(
        status(&app, existing, &cookie).await,
        json!({"hall_admission_enabled": false})
    );
    assert_eq!(
        status(&app, new, &cookie).await,
        json!({"hall_admission_enabled": false})
    );
    request(
        &app,
        activate(existing)
            .header("X-CSRF-Token", CSRF)
            .body(Body::empty())
            .unwrap(),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    request(
        &app,
        activate(existing)
            .header("Cookie", &cookie)
            .body(Body::empty())
            .unwrap(),
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(
        status(&app, existing, &cookie).await,
        json!({"hall_admission_enabled": false})
    );
    for _ in 0..2 {
        let result = request(
            &app,
            activate(existing)
                .header("Cookie", &cookie)
                .header("X-CSRF-Token", CSRF)
                .body(Body::empty())
                .unwrap(),
            StatusCode::OK,
        )
        .await;
        assert_eq!(result, Some(json!({"hall_admission_enabled": true})));
    }

    request(
        &app,
        Request::put(status_path(existing))
            .header("Origin", ORIGIN)
            .header("Cookie", &cookie)
            .header("X-CSRF-Token", CSRF)
            .header("Content-Type", "application/json")
            .body(Body::from(r#"{"hall_admission_enabled":false}"#))
            .unwrap(),
        StatusCode::METHOD_NOT_ALLOWED,
    )
    .await;
    let reverted = sqlx::query("UPDATE contests SET hall_admission_enabled = FALSE WHERE id = $1")
        .bind(existing)
        .execute(&pool)
        .await;
    assert!(reverted.is_err());
    assert_eq!(
        status(&app, existing, &cookie).await,
        json!({"hall_admission_enabled": true})
    );
    assert_eq!(
        status(&app, new, &cookie).await,
        json!({"hall_admission_enabled": false})
    );
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn two_badge_settings_forms_opened_before_activation_cannot_reset_it() {
    let pool = disposable_database().await;
    migrate(&pool).await.unwrap();
    let contest = add_contest(&pool).await;
    let cookie = admin_cookie(&pool).await;
    let badge_sheet = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
         VALUES ($1, 'TEST_CHECKIN', 0, 'https://example.test/checkin', $2)",
    )
    .bind(contest)
    .bind(json!({
        "number": "Number", "univ": "University", "team": "Team", "con1": "Con1",
        "con2": "Con2", "con3": "Con3", "registration_status": "Status",
        "registration_comment": "Comment"
    }))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
         VALUES ($1, 'TEST_BADGES', 0, 'https://example.test/badges', $2)",
    )
    .bind(badge_sheet)
    .bind(json!({
        "request_id": "Request ID", "category": "Category", "number": "Number", "name": "Name",
        "surname": "Surname", "univ": "University", "team": "Team", "status": "Status",
        "source": "Source", "created_by": "Created by", "contest": "Contest"
    }))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex)
         VALUES ($1, $2, 'Contestant', '#B72D20')",
    )
    .bind(Uuid::new_v4())
    .bind(badge_sheet)
    .execute(&pool)
    .await
    .unwrap();
    let app = app_with_config(
        pool,
        None,
        AdminConfig::from_origin(Some(ORIGIN.into()))
            .unwrap()
            .with_test_sheets(None, Some("TEST_BADGES".into()), None),
    );

    let forms = [json!("Contestant"), Value::Null].map(|category| {
        Request::post("/api/admin/badges/links")
            .header("Origin", ORIGIN)
            .header("Cookie", &cookie)
            .header("X-CSRF-Token", CSRF)
            .header("Content-Type", "application/json")
            .body(Body::from(
                json!({
                    "contest_id": contest,
                    "badge_sheet_id": badge_sheet,
                    "replacement_badge_category": category,
                    "hall_admission_enabled": false,
                })
                .to_string(),
            ))
            .unwrap()
    });
    request(
        &app,
        activate(contest)
            .header("Cookie", &cookie)
            .header("X-CSRF-Token", CSRF)
            .body(Body::empty())
            .unwrap(),
        StatusCode::OK,
    )
    .await;
    for (form, category) in forms.into_iter().zip([json!("Contestant"), Value::Null]) {
        let saved = request(&app, form, StatusCode::OK).await.unwrap();
        assert_eq!(saved["replacement_badge_category"], category);
        assert_eq!(
            status(&app, contest, &cookie).await,
            json!({"hall_admission_enabled": true})
        );
    }
}
