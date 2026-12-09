use icpc_check_in_backend::sheets::{list_tabs, read_tab};

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{admin_auth::AdminConfig, app_with_config, migrate};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires the two explicitly authorized TEST spreadsheet IDs and a service-account file"]
async fn authorized_test_spreadsheets_are_discoverable_and_readable() {
    let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").unwrap();
    for (variable, title, expected_header) in [
        ("CHECKIN_TEST_SPREADSHEET_ID", "data-storage", "Number"),
        ("BADGES_TEST_SPREADSHEET_ID", "queue", "Request ID"),
    ] {
        let id = std::env::var(variable).unwrap();
        assert!(!id.is_empty());
        let tabs = list_tabs(&id, &id, &credential).await.unwrap();
        let gid = tabs.iter().find(|tab| tab.title == title).unwrap().gid;
        let (selected, rows) = read_tab(&id, &id, gid, &credential).await.unwrap();
        assert_eq!(selected.title, title);
        assert!(rows.first().unwrap().contains(&expected_header.to_owned()));
        assert!(
            list_tabs("UNAUTHORIZED_ID", &id, &credential)
                .await
                .is_err()
        );
    }
}

#[tokio::test]
#[ignore = "requires authorized TEST BADGES read access"]
async fn authorized_test_badges_queue_has_attribution_columns() {
    let id = std::env::var("BADGES_TEST_SPREADSHEET_ID").unwrap();
    let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").unwrap();
    let gid = list_tabs(&id, &id, &credential)
        .await
        .unwrap()
        .into_iter()
        .find(|tab| tab.title == "queue")
        .unwrap()
        .gid;
    let (tab, rows) = read_tab(&id, &id, gid, &credential).await.unwrap();
    assert_eq!(tab.title, "queue");
    let headers = &rows[0];
    let updated = headers
        .iter()
        .position(|name| name == "Last updated")
        .unwrap();
    let author = headers.iter().position(|name| name == "By whom").unwrap();
    let populated: Vec<_> = rows
        .iter()
        .skip(1)
        .filter(|row| row.iter().any(|cell| !cell.is_empty()))
        .collect();
    for row in &populated {
        assert!(!row.get(updated).is_none_or(String::is_empty));
        assert!(!row.get(author).is_none_or(String::is_empty));
    }
    println!(
        "verified attribution columns and {} populated TEST queue rows",
        populated.len()
    );
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL and explicitly authorized TEST BADGES read access"]
async fn admin_badge_preview_and_save_keep_existing_google_rows_unchanged() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let badge_id = std::env::var("BADGES_TEST_SPREADSHEET_ID").unwrap();
    let checkin_id = std::env::var("CHECKIN_TEST_SPREADSHEET_ID").unwrap();
    let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").unwrap();
    let badge_gid = list_tabs(&badge_id, &badge_id, &credential)
        .await
        .unwrap()
        .into_iter()
        .find(|tab| tab.title == "queue")
        .unwrap()
        .gid;
    let before = read_tab(&badge_id, &badge_id, badge_gid, &credential)
        .await
        .unwrap()
        .1;
    let binding_exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM badge_sheets WHERE spreadsheet_id = $1)")
            .bind(&badge_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !binding_exists,
        "use a disposable test database without an existing BADGES binding"
    );
    let contest_id = Uuid::new_v4();
    let actor_id = Uuid::new_v4();
    let token = Uuid::new_v4().simple().to_string().repeat(2);
    let token_hash = format!("{:x}", Sha256::digest(token.as_bytes()));
    let session_id = Uuid::new_v4();
    sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1, $2, 'unused-test-hash', FALSE)")
        .bind(actor_id).bind(format!("badge_{}", actor_id.simple())).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1, $2, $3, 'csrf-test', now() + interval '1 hour')")
        .bind(session_id).bind(actor_id).bind(token_hash).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Badge connection test')")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    let mapping = json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3",
        "organizer_comment":"Comment","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":[]});
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1, $2, 0, 'https://docs.google.com/spreadsheets/d/DB_ONLY_TEST/edit', $3)")
        .bind(contest_id).bind(format!("DB_ONLY_{}", contest_id.simple())).bind(mapping).execute(&pool).await.unwrap();
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some("http://127.0.0.1:5173".into()))
            .unwrap()
            .with_test_sheets(
                Some(checkin_id),
                Some(badge_id.clone()),
                Some(credential.clone()),
            ),
    );
    let config = json!({"contest_id": contest_id, "spreadsheet_url": format!("https://docs.google.com/spreadsheets/d/{badge_id}/edit?gid={badge_gid}"), "sheet_gid": badge_gid,
        "columns": {"request_id":"Request ID","category":"Category","number":"Number","name":"Name","surname":"Surname","univ":"Univ","team":"Team",
            "status":"Status","source":"Source","created_by":"Created by","contest":"Contest",
            "last_updated":"Last updated","by_whom":"By whom"},
        "replacement_badge_category":"Contestant"});
    let cookie = format!("icpc_admin_session={token}");
    let preview = post(
        &app,
        "/api/admin/contests/badges/preview",
        &cookie,
        &config,
        false,
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    let body = response_json(preview).await;
    assert_eq!(body["missing_columns"], json!([]));
    assert_eq!(body["problems"], json!([]));
    assert!(body["row_count"].is_u64());
    let apply = json!({"config": config, "digest": body["digest"], "confirm_create_columns": false, "confirm_reconfiguration": false});
    let saved = post(
        &app,
        "/api/admin/contests/badges/apply",
        &cookie,
        &apply,
        true,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let saved_body = response_json(saved).await;
    assert_eq!(saved_body["replacement_badge_category"], "Contestant");
    assert_eq!(saved_body["badge_gid"], badge_gid);
    let audit_count: i64 = sqlx::query_scalar("SELECT count(*) FROM contest_config_audit WHERE contest_id = $1 AND action = 'badge_config'")
        .bind(contest_id).fetch_one(&pool).await.unwrap();
    assert_eq!(audit_count, 1);
    let after = read_tab(&badge_id, &badge_id, badge_gid, &credential)
        .await
        .unwrap()
        .1;
    assert_eq!(before, after);
    cleanup(&pool, contest_id, actor_id, session_id).await;
}

async fn post(
    app: &axum::Router,
    path: &str,
    cookie: &str,
    body: &Value,
    mutate: bool,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json")
        .header("cookie", cookie);
    if mutate {
        request = request
            .header("origin", "http://127.0.0.1:5173")
            .header("x-csrf-token", "csrf-test");
    }
    app.clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn cleanup(pool: &PgPool, contest_id: Uuid, actor_id: Uuid, session_id: Uuid) {
    sqlx::query("DELETE FROM contest_config_audit WHERE contest_id = $1")
        .bind(contest_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM checkin_bindings WHERE contest_id = $1")
        .bind(contest_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM contests WHERE id = $1")
        .bind(contest_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM badge_categories WHERE badge_sheet_id IN (SELECT id FROM badge_sheets WHERE spreadsheet_id = $1)")
        .bind(std::env::var("BADGES_TEST_SPREADSHEET_ID").unwrap()).execute(pool).await.unwrap();
    sqlx::query("DELETE FROM badge_sheets WHERE id NOT IN (SELECT badge_sheet_id FROM contests WHERE badge_sheet_id IS NOT NULL) AND spreadsheet_id = $1")
        .bind(std::env::var("BADGES_TEST_SPREADSHEET_ID").unwrap()).execute(pool).await.unwrap();
    sqlx::query("DELETE FROM admin_sessions WHERE id = $1")
        .bind(session_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM admin_accounts WHERE id = $1")
        .bind(actor_id)
        .execute(pool)
        .await
        .unwrap();
}
