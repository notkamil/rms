use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    admin_auth::AdminConfig,
    app_with_config,
    import::{ColumnMapping, ImportConfig, parse_rows},
    migrate,
    team_store::{import_teams_with_actor, snapshot},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

fn config(id: Uuid) -> ImportConfig {
    ImportConfig {
        contest_id: id,
        contest_name: "Test contest".into(),
        spreadsheet_url: "https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0".into(),
        sheet_gid: 0,
        source_sheet_gid: None,
        columns: ColumnMapping {
            number: "Number".into(),
            univ: "Univ".into(),
            team: "Team".into(),
            con1: "Con1".into(),
            con2: "Con2".into(),
            con3: "Con3".into(),
            organizer_comment: Some("Comment".into()),
            registration_status: "STATUS".into(),
            registration_comment: "REG_COMMENT".into(),
            last_updated: None,
            by_whom: None,
            material_columns: vec!["TRD".into()],
        },
    }
}

fn rows() -> Vec<Vec<String>> {
    vec![
        vec![
            "Number",
            "Univ",
            "Team",
            "Con1",
            "Con2",
            "Con3",
            "Comment",
            "STATUS",
            "NEW_STATUS",
            "REG_COMMENT",
            "TRD",
            "DICT",
        ],
        vec![
            "007",
            "Northbridge",
            "Lights",
            "A",
            "",
            "C",
            "Organizer note",
            "",
            "",
            "",
            "",
            "",
        ],
    ]
    .into_iter()
    .map(|row| row.into_iter().map(str::to_owned).collect())
    .collect()
}

async fn pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    pool
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn shared_badges_links_keep_existing_sheet_and_audit_changes() {
    let pool = pool().await;
    let actor = Uuid::new_v4();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let sheet = Uuid::new_v4();
    let sheet_name = format!("TEST_BADGES_{}", sheet.simple());
    sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1, $2, 'unused-test-hash', FALSE)")
        .bind(actor).bind(format!("admin_{}", actor.simple())).execute(&pool).await.unwrap();
    for contest in [first, second] {
        let mut cfg = config(contest);
        let spreadsheet_id = format!("TEST_{}", contest.simple());
        cfg.spreadsheet_url =
            format!("https://docs.google.com/spreadsheets/d/{spreadsheet_id}/edit?gid=0");
        let teams = parse_rows(&rows(), &cfg.columns).unwrap();
        import_teams_with_actor(&pool, &cfg, &spreadsheet_id, &teams, true, Some(actor))
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping, last_checked_at) VALUES ($1,$2,0,$3,$4,now())")
        .bind(sheet).bind(&sheet_name).bind(format!("https://docs.google.com/spreadsheets/d/{sheet_name}/edit"))
        .bind(json!({"request_id":"Request ID","category":"Category","number":"Number","name":"Name","surname":"Surname","univ":"Univ","team":"Team","status":"Status","source":"Source","created_by":"Created by","contest":"Contest"}))
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order) VALUES ($1,$2,'Contestant','#228833',0)")
        .bind(Uuid::new_v4()).bind(sheet).execute(&pool).await.unwrap();
    sqlx::query("UPDATE contests SET badge_sheet_id = $2 WHERE id = $1")
        .bind(first)
        .bind(sheet)
        .execute(&pool)
        .await
        .unwrap();
    let token = Uuid::new_v4().simple().to_string().repeat(2);
    sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1, $2, $3, 'csrf-test', now() + interval '1 hour')")
        .bind(Uuid::new_v4()).bind(actor).bind(format!("{:x}", Sha256::digest(token.as_bytes())))
        .execute(&pool).await.unwrap();
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some("http://127.0.0.1:5173".into()))
            .unwrap()
            .with_test_sheets(None, Some(sheet_name), None),
    );
    let request = |path: String, payload: serde_json::Value| {
        Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .header("origin", "http://127.0.0.1:5173")
            .header("cookie", format!("icpc_admin_session={token}"))
            .header("x-csrf-token", "csrf-test")
            .body(Body::from(payload.to_string()))
            .unwrap()
    };

    let invalid = json!({"contest_id": second, "badge_sheet_id": sheet,
        "replacement_badge_category": "Unknown"});
    assert_eq!(
        app.clone()
            .oneshot(request("/api/admin/badges/links".into(), invalid))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let valid = json!({"contest_id": second, "badge_sheet_id": sheet,
        "replacement_badge_category": "Contestant"});
    let response = app
        .clone()
        .oneshot(request("/api/admin/badges/links".into(), valid))
        .await
        .unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let linked: (Option<Uuid>, Option<String>) = sqlx::query_as(
        "SELECT badge_sheet_id, replacement_badge_category FROM contests WHERE id = $1",
    )
    .bind(second)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked, (Some(sheet), Some("Contestant".into())));
    let remove_first = format!("/api/admin/badges/links/{first}/remove");
    assert_eq!(
        app.clone()
            .oneshot(request(remove_first, json!({})))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let remove_last = format!("/api/admin/badges/links/{second}/remove");
    assert_eq!(
        app.clone()
            .oneshot(request(remove_last, json!({})))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let remaining_links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM contests WHERE badge_sheet_id = $1")
            .bind(sheet)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_links, 0);
    let remaining_sheet: i64 =
        sqlx::query_scalar("SELECT count(*) FROM badge_sheets WHERE id = $1")
            .bind(sheet)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_sheet, 1);
    let overview = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/badges/overview")
                .header("cookie", format!("icpc_admin_session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overview.status(), StatusCode::OK);
    let overview_body = axum::body::to_bytes(overview.into_body(), usize::MAX)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&overview_body).unwrap()["sheet"]["id"],
        json!(sheet.to_string())
    );
    let relink = json!({"contest_id": first, "badge_sheet_id": sheet,
        "replacement_badge_category": "Contestant"});
    assert_eq!(
        app.oneshot(request("/api/admin/badges/links".into(), relink))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM contest_config_audit WHERE action IN ('badge_link','badge_unlink') AND contest_id IN ($1,$2)")
        .bind(first).bind(second).fetch_one(&pool).await.unwrap();
    assert_eq!(audit, 4);
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn admin_mapping_changes_are_versioned_audited_and_blocked_after_registration() {
    let pool = pool().await;
    let actor = Uuid::new_v4();
    let contest = Uuid::new_v4();
    sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1, $2, 'unused-test-hash', FALSE)")
        .bind(actor).bind(format!("admin_{}", actor.simple())).execute(&pool).await.unwrap();
    let original = config(contest);
    let teams = parse_rows(&rows(), &original.columns).unwrap();
    let first = import_teams_with_actor(&pool, &original, "TEST_ID", &teams, true, Some(actor))
        .await
        .unwrap();
    assert!(!first.already_imported);
    let team_id: Uuid =
        sqlx::query_scalar("SELECT id FROM teams WHERE contest_id = $1 AND number = '007'")
            .bind(contest)
            .fetch_one(&pool)
            .await
            .unwrap();
    let repeated = import_teams_with_actor(&pool, &original, "TEST_ID", &teams, true, Some(actor))
        .await
        .unwrap();
    assert!(!repeated.configuration_changed);

    let mut invalid_material_change = config(contest);
    invalid_material_change.columns.material_columns = vec!["DICT".into()];
    let changed_teams = parse_rows(&rows(), &invalid_material_change.columns).unwrap();
    assert!(
        import_teams_with_actor(
            &pool,
            &invalid_material_change,
            "TEST_ID",
            &changed_teams,
            false,
            Some(actor),
        )
        .await
        .err()
        .unwrap()
        .contains("materials are fixed")
    );

    let mut changed = config(contest);
    changed.columns.registration_status = "NEW_STATUS".into();
    let changed_teams = parse_rows(&rows(), &changed.columns).unwrap();
    let dry_run = import_teams_with_actor(
        &pool,
        &changed,
        "TEST_ID",
        &changed_teams,
        false,
        Some(actor),
    )
    .await
    .unwrap();
    assert!(dry_run.configuration_changed);
    let applied = import_teams_with_actor(
        &pool,
        &changed,
        "TEST_ID",
        &changed_teams,
        true,
        Some(actor),
    )
    .await
    .unwrap();
    assert!(applied.configuration_changed && applied.already_imported);
    let current_team_id: Uuid =
        sqlx::query_scalar("SELECT id FROM teams WHERE contest_id = $1 AND number = '007'")
            .bind(contest)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(team_id, current_team_id);
    let binding = sqlx::query(
        "SELECT mapping_version, column_mapping FROM checkin_bindings WHERE contest_id = $1",
    )
    .bind(contest)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(binding.get::<i32, _>("mapping_version"), 2);
    assert_eq!(
        binding.get::<serde_json::Value, _>("column_mapping")["registration_status"],
        "NEW_STATUS"
    );
    let materials = sqlx::query(
        "SELECT key, is_enabled FROM material_types WHERE contest_id = $1 ORDER BY key",
    )
    .bind(contest)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(materials.len(), 1);
    assert_eq!(materials[0].get::<String, _>("key"), "TRD");
    assert!(materials[0].get::<bool, _>("is_enabled"));
    let mobile_snapshot = snapshot(&pool, contest).await.unwrap().unwrap();
    assert_eq!(mobile_snapshot.material_types[0].key, "TRD");
    assert_eq!(mobile_snapshot.material_types[0].display_name, "TRD");
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM contest_config_audit WHERE contest_id = $1")
            .bind(contest)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audit, 2);

    let session_id = Uuid::new_v4();
    let token = Uuid::new_v4().simple().to_string().repeat(2);
    sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1, $2, $3, 'csrf-test', now() + interval '1 hour')")
        .bind(session_id).bind(actor).bind(format!("{:x}", Sha256::digest(token.as_bytes())))
        .execute(&pool).await.unwrap();
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some("http://127.0.0.1:5173".into())).unwrap(),
    );
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/contests")
                .header("cookie", format!("icpc_admin_session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let contests: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let current = contests
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == contest.to_string())
        .unwrap();
    assert_eq!(current["materials"], json!(["TRD"]));
    let path = format!("/api/admin/contests/{contest}/materials");
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&path)
                .header("content-type", "application/json")
                .header("origin", "http://127.0.0.1:5173")
                .header("cookie", format!("icpc_admin_session={token}"))
                .header("x-csrf-token", "csrf-test")
                .body(Body::from("[]"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let saved_label: String = sqlx::query_scalar(
        "SELECT display_name FROM material_types WHERE contest_id = $1 AND key = 'TRD'",
    )
    .bind(contest)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved_label, "TRD");
    let audit: i64 =
        sqlx::query_scalar("SELECT count(*) FROM contest_config_audit WHERE contest_id = $1")
            .bind(contest)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audit, 2);

    sqlx::query("INSERT INTO registrations (id, team_id, source_revision_at_registration, created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id) VALUES ($1, $2, 1, 'admin', $3, 'admin', $3)")
        .bind(Uuid::new_v4()).bind(team_id).bind(actor).execute(&pool).await.unwrap();
    assert!(
        import_teams_with_actor(&pool, &original, "TEST_ID", &teams, true, Some(actor))
            .await
            .err()
            .unwrap()
            .contains("administrative reconciliation")
    );
    let version: i32 =
        sqlx::query_scalar("SELECT mapping_version FROM checkin_bindings WHERE contest_id = $1")
            .bind(contest)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version, 2);

    sqlx::query("DELETE FROM registrations WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM team_slots WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM teams WHERE contest_id = $1")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM material_types WHERE contest_id = $1")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM contest_config_audit WHERE contest_id = $1")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM checkin_bindings WHERE contest_id = $1")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM contests WHERE id = $1")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM admin_sessions WHERE id = $1")
        .bind(session_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM admin_accounts WHERE id = $1")
        .bind(actor)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn config_routes_require_admin_session_before_discovery_or_apply() {
    let pool = pool().await;
    let app = app_with_config(
        pool,
        None,
        AdminConfig::from_origin(Some("http://127.0.0.1:5173".into()))
            .unwrap()
            .with_test_sheets(
                Some("TEST_ID".into()),
                Some("BADGES_ID".into()),
                Some("/absent/credential.json".into()),
            ),
    );
    for path in [
        "/api/admin/contests",
        "/api/admin/sheets/checkin/tabs?url=https://docs.google.com/spreadsheets/d/TEST_ID/edit",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    let old = config(Uuid::new_v4());
    let body = json!({"config": {"contest_id":old.contest_id, "contest_name":old.contest_name,
        "spreadsheet_url":old.spreadsheet_url, "source_sheet_gid":0,
        "existing_target_gid":null, "new_target_title":"check-in", "columns":old.columns},
        "digest": "x", "confirm_create_columns": false, "confirm_reconfiguration": false});
    let request = Request::builder()
        .method("POST")
        .uri("/api/admin/contests/checkin/apply")
        .header("content-type", "application/json")
        .header("origin", "http://127.0.0.1:5173")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}
