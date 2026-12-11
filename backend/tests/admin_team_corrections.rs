use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    admin_auth::AdminConfig,
    app_with_config, migrate,
    registration::{ConfirmRegistration, RegistrationResult, confirm_as_admin},
    registration_conflicts::RegistrationSnapshot,
    registration_snapshot,
};
use sha2::{Digest, Sha256};
use sqlx::{Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn admin_registration_and_edit_use_versioned_audit_and_sheets_outbox() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();

    let admin_id = Uuid::new_v4();
    let contest_id = Uuid::new_v4();
    let team_id = Uuid::new_v4();
    sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1, $2, 'unused-test-hash', FALSE)")
        .bind(admin_id).bind(format!("admin_{}", admin_id.simple()))
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Admin correction test')")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1, $2, '007', 1)",
    )
    .bind(team_id)
    .bind(contest_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1, 1, 'Ada Mercer')",
    )
    .bind(team_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1, $2, 0, $3, $4)")
        .bind(contest_id).bind(format!("TEST_{}", contest_id.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .bind(serde_json::json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":[]}))
        .execute(&pool).await.unwrap();

    let before = RegistrationSnapshot::empty(1);
    let after = RegistrationSnapshot {
        version: 1,
        free_comment: "Admin note".into(),
        ..before.clone()
    };
    let first = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: None,
        source_revision: 1,
        base_version: 0,
        organizer_comment_ack: false,
        participant_changes: vec![],
        free_comment: after.free_comment.clone(),
        received_materials: vec![],
    };
    let accepted = confirm_as_admin(
        &pool,
        contest_id,
        team_id,
        &first,
        admin_id,
        before,
        after.clone(),
    )
    .await
    .unwrap();
    assert_eq!(accepted.outcome, "accepted");
    assert_eq!(accepted.version, Some(1));
    let retry = confirm_as_admin(
        &pool,
        contest_id,
        team_id,
        &first,
        admin_id,
        RegistrationSnapshot::empty(1),
        after.clone(),
    )
    .await
    .unwrap();
    assert_eq!(retry, accepted);

    let next = RegistrationSnapshot {
        version: 2,
        free_comment: "Corrected note".into(),
        ..after.clone()
    };
    let token = Uuid::new_v4().simple().to_string().repeat(2);
    sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1, $2, $3, 'csrf-test', now() + interval '1 hour')")
        .bind(Uuid::new_v4()).bind(admin_id).bind(format!("{:x}", Sha256::digest(token.as_bytes())))
        .execute(&pool).await.unwrap();
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some("http://127.0.0.1:5173".into())).unwrap(),
    );
    let route = format!("/api/admin/contests/{contest_id}/teams/{team_id}/registration");
    let edit_id = Uuid::new_v4();
    let edit_payload = serde_json::json!({"operation_id": edit_id, "before": after, "after": next,
        "organizer_comment_ack": false});
    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&route)
                .header("content-type", "application/json")
                .header("origin", "http://127.0.0.1:5173")
                .body(Body::from(edit_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    let request = |payload: serde_json::Value| {
        Request::builder()
            .method("POST")
            .uri(&route)
            .header("content-type", "application/json")
            .header("origin", "http://127.0.0.1:5173")
            .header("cookie", format!("icpc_admin_session={token}"))
            .header("x-csrf-token", "csrf-test")
            .body(Body::from(payload.to_string()))
            .unwrap()
    };
    let edited_response = app
        .clone()
        .oneshot(request(edit_payload.clone()))
        .await
        .unwrap();
    assert_eq!(edited_response.status(), StatusCode::OK);
    let edited: RegistrationResult = serde_json::from_slice(
        &to_bytes(edited_response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(edited.outcome, "accepted");
    assert_eq!(edited.version, Some(2));
    assert_eq!(edited.status.as_deref(), Some("REG WITH COMM"));
    let snapshot =
        registration_snapshot::load(&mut pool.acquire().await.unwrap(), contest_id, team_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(Some(snapshot.id), accepted.registration_id);
    assert_eq!(snapshot.version, 2);
    assert_eq!(snapshot.free_comment, "Corrected note");
    assert_eq!(snapshot.created_by_kind, "admin");
    assert_eq!(snapshot.created_by_id, admin_id);
    assert_eq!(snapshot.last_changed_by_kind, "admin");
    assert_eq!(snapshot.last_changed_by_id, admin_id);
    assert_eq!(snapshot.organizer_comment_ack_hash, None);
    assert_eq!(snapshot.organizer_comment_ack_at, None);

    let stale_id = Uuid::new_v4();
    let stale_payload = serde_json::json!({"operation_id": stale_id,
        "before": edit_payload["before"], "after": edit_payload["after"]});
    let stale_response = app.oneshot(request(stale_payload)).await.unwrap();
    assert_eq!(stale_response.status(), StatusCode::CONFLICT);
    let stale_result: RegistrationResult =
        serde_json::from_slice(&to_bytes(stale_response.into_body(), 100_000).await.unwrap())
            .unwrap();
    assert_eq!(stale_result.outcome, "conflict");
    assert!(stale_result.conflict_id.is_none());
    assert_eq!(
        registration_snapshot::load(&mut pool.acquire().await.unwrap(), contest_id, team_id)
            .await
            .unwrap(),
        Some(snapshot)
    );

    let registration = sqlx::query("SELECT version, created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id FROM registrations WHERE team_id = $1")
        .bind(team_id).fetch_one(&pool).await.unwrap();
    assert_eq!(registration.get::<i64, _>("version"), 2);
    assert_eq!(registration.get::<String, _>("created_by_kind"), "admin");
    assert_eq!(registration.get::<Uuid, _>("created_by_id"), admin_id);
    assert_eq!(
        registration.get::<String, _>("last_changed_by_kind"),
        "admin"
    );
    assert_eq!(registration.get::<Uuid, _>("last_changed_by_id"), admin_id);
    let audit_count: i64 = sqlx::query_scalar("SELECT count(*) FROM registration_audit WHERE actor_admin_id = $1 AND operation_id IN ($2, $3)")
        .bind(admin_id).bind(first.operation_id).bind(stale_id)
        .fetch_one(&pool).await.unwrap();
    assert_eq!(audit_count, 1);
    let edited_audit_count: i64 = sqlx::query_scalar("SELECT count(*) FROM registration_audit WHERE actor_admin_id = $1 AND action = 'registration.edit' AND registration_id = $2")
        .bind(admin_id).bind(accepted.registration_id.unwrap()).fetch_one(&pool).await.unwrap();
    assert_eq!(edited_audit_count, 1);
    let outbox = sqlx::query("SELECT desired_version, state FROM sheets_outbox WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(outbox.get::<i64, _>("desired_version"), 2);
    assert_eq!(outbox.get::<String, _>("state"), "pending");
    let conflicts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM sync_conflicts WHERE team_id = $1")
            .bind(team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(conflicts, 0);
}
