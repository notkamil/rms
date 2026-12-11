use std::env;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    app_with_dev_token,
    checkin_conflicts::{self, ResolveRequest},
    checkin_outbox::CheckinProjection,
    migrate, registration_snapshot,
};
use serde_json::json;
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture() -> (
    PgPool,
    Uuid,
    Uuid,
    Uuid,
    Uuid,
    CheckinProjection,
    CheckinProjection,
) {
    let url = env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL required");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let admin = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO admin_accounts (id, username, password_hash) VALUES ($1,$2,'fixture-only')",
    )
    .bind(admin)
    .bind(format!("checkin-{}", admin.simple()))
    .execute(&pool)
    .await
    .unwrap();
    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let other_team = Uuid::new_v4();
    let registration = Uuid::new_v4();
    let outbox = Uuid::new_v4();
    let conflict = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1,'Reconcile test')")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    for (id, number) in [(team, "007"), (other_team, "008")] {
        sqlx::query(
            "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,$3,1)",
        )
        .bind(id)
        .bind(contest)
        .bind(number)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(contest).bind(format!("TEST_{}",contest.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .bind(json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":["pack"]}))
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO material_types (id, contest_id, key, display_name) VALUES ($1,$2,'pack','Pack')")
        .bind(Uuid::new_v4()).bind(contest).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO registrations (id, team_id, source_revision_at_registration, created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id) VALUES ($1,$2,1,'admin',$3,'admin',$3)")
        .bind(registration).bind(team).bind(admin).execute(&pool).await.unwrap();
    let previous = CheckinProjection {
        status: "REGISTRED".into(),
        comment: String::new(),
        materials: vec![("pack".into(), "FALSE".into())],
        metadata: None,
    };
    let observed = CheckinProjection {
        status: "REG WITH COMM".into(),
        comment: "Manual note".into(),
        materials: vec![("pack".into(), "TRUE".into())],
        metadata: None,
    };
    // The outbox/conflict references are cyclic; create the outbox first, then the conflict and pointer.
    sqlx::query("INSERT INTO sheets_outbox (id, contest_id, team_id, desired_version, delivered_version, state, last_delivered_projection) VALUES ($1,$2,$3,1,1,'blocked',$4)")
        .bind(outbox).bind(contest).bind(team).bind(json!(previous)).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO sheets_conflicts (id, outbox_id, kind, previous_projection, observed_projection, desired_projection) VALUES ($1,$2,'checkin_external',$3,$4,$3)")
        .bind(conflict).bind(outbox).bind(json!(previous)).bind(json!(observed)).execute(&pool).await.unwrap();
    sqlx::query("UPDATE sheets_outbox SET conflict_id = $2 WHERE id = $1")
        .bind(outbox)
        .bind(conflict)
        .execute(&pool)
        .await
        .unwrap();
    (pool, admin, contest, team, conflict, previous, observed)
}

fn request(resolution: &str, observed: &CheckinProjection) -> ResolveRequest {
    ResolveRequest {
        resolution: resolution.into(),
        expected_registration_version: 1,
        expected_desired_version: 1,
        expected_observed_projection: observed.clone(),
    }
}

async fn cleanup(pool: &PgPool, contest: Uuid, admin: Uuid) {
    for statement in [
        "DELETE FROM change_events WHERE contest_id = $1",
        "DELETE FROM registration_audit WHERE registration_id IN (SELECT r.id FROM registrations r JOIN teams t ON t.id = r.team_id WHERE t.contest_id = $1)",
        "DELETE FROM client_operations WHERE contest_id = $1",
        "DELETE FROM registration_materials WHERE registration_id IN (SELECT r.id FROM registrations r JOIN teams t ON t.id = r.team_id WHERE t.contest_id = $1)",
        "DELETE FROM participant_changes WHERE registration_id IN (SELECT r.id FROM registrations r JOIN teams t ON t.id = r.team_id WHERE t.contest_id = $1)",
        "UPDATE sheets_outbox SET conflict_id = NULL WHERE contest_id = $1",
        "DELETE FROM sheets_conflicts WHERE outbox_id IN (SELECT id FROM sheets_outbox WHERE contest_id = $1)",
        "DELETE FROM sheets_outbox WHERE contest_id = $1",
        "DELETE FROM registrations WHERE team_id IN (SELECT id FROM teams WHERE contest_id = $1)",
        "DELETE FROM material_types WHERE contest_id = $1",
        "DELETE FROM checkin_bindings WHERE contest_id = $1",
        "DELETE FROM teams WHERE contest_id = $1",
        "DELETE FROM contests WHERE id = $1",
    ] {
        sqlx::query(statement)
            .bind(contest)
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM admin_accounts WHERE id = $1")
        .bind(admin)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to disposable PostgreSQL"]
async fn manual_conversion_audits_and_unblocks_only_affected_team() {
    let (pool, admin, contest, team, conflict, previous, observed) = fixture().await;
    let detail = checkin_conflicts::detail(&pool, conflict)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.previous_projection, Some(previous.clone()));
    assert_eq!(detail.observed_projection, observed);
    assert!(detail.can_apply_manual);
    let preview = detail.manual_conversion_preview.unwrap();
    assert_eq!(preview.free_comment, "Manual note");
    assert_eq!(preview.received_materials, vec!["pack"]);
    let before = registration_snapshot::load(&mut pool.acquire().await.unwrap(), contest, team)
        .await
        .unwrap()
        .unwrap();
    let stale = checkin_conflicts::resolve_with_observed(
        &pool,
        conflict,
        admin,
        &request("apply_manual", &observed),
        &previous,
    )
    .await
    .unwrap_err();
    assert_eq!(stale.0, StatusCode::CONFLICT);
    assert_eq!(
        registration_snapshot::load(&mut pool.acquire().await.unwrap(), contest, team)
            .await
            .unwrap()
            .as_ref(),
        Some(&before)
    );
    let accepted = checkin_conflicts::resolve_with_observed(
        &pool,
        conflict,
        admin,
        &request("apply_manual", &observed),
        &observed,
    )
    .await
    .unwrap();
    assert_eq!(accepted.registration_version, 2);
    let snapshot = registration_snapshot::load(&mut pool.acquire().await.unwrap(), contest, team)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.id, before.id);
    assert_eq!(snapshot.version, 2);
    assert_eq!(snapshot.free_comment, "Manual note");
    assert_eq!(snapshot.last_changed_by_id, admin);
    assert_eq!(snapshot.last_changed_by_kind, "admin");
    assert_eq!(snapshot.materials.len(), 1);
    let mark = &snapshot.materials[0];
    assert_eq!(mark.key, "pack");
    assert!(mark.received);
    assert_eq!(mark.updated_by, None);
    assert_eq!(mark.updated_by_admin_id, Some(admin));
    assert_eq!(mark.updated_at, snapshot.updated_at);
    // Supply the observed row locally in place of a live Google read, then
    // check what an existing client sees through the original HTTP route.
    let response = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::get(format!("/api/dev/contests/{contest}/snapshot"))
                .header("authorization", "Bearer test-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let client: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap();
    let updated = &client["teams"][0];
    assert_eq!(updated["id"], team.to_string());
    assert_eq!(updated["registration_id"], before.id.to_string());
    assert_eq!(updated["registration_version"], 2);
    assert_eq!(updated["free_comment"], "Manual note");
    assert_eq!(updated["received_materials"], json!(["pack"]));
    assert_eq!(updated["sheets_state"], "pending");
    let state: (i64, String) =
        sqlx::query_as("SELECT version, free_comment FROM registrations WHERE team_id = $1")
            .bind(team)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, (2, "Manual note".into()));
    let received: bool = sqlx::query_scalar("SELECT received FROM registration_materials rm JOIN registrations r ON r.id = rm.registration_id WHERE r.team_id = $1")
        .bind(team).fetch_one(&pool).await.unwrap();
    assert!(received);
    let outbox: (String,i64,Option<Uuid>,serde_json::Value) = sqlx::query_as("SELECT state, desired_version, conflict_id, approved_observed_projection FROM sheets_outbox WHERE team_id = $1")
        .bind(team).fetch_one(&pool).await.unwrap();
    assert_eq!(outbox.0, "pending");
    assert_eq!(outbox.1, 2);
    assert_eq!(outbox.2, None);
    assert_eq!(outbox.3, json!(observed));
    let audited: i64 = sqlx::query_scalar("SELECT count(*) FROM registration_audit WHERE registration_id = (SELECT id FROM registrations WHERE team_id = $1) AND action = 'sheets.manual_reconcile' AND actor_admin_id = $2")
        .bind(team).bind(admin).fetch_one(&pool).await.unwrap();
    assert_eq!(audited, 1);
    let later = checkin_conflicts::resolve_with_observed(
        &pool,
        conflict,
        admin,
        &request("keep_postgresql", &observed),
        &observed,
    )
    .await
    .unwrap_err();
    assert_eq!(later.0, StatusCode::CONFLICT);
    cleanup(&pool, contest, admin).await;
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to disposable PostgreSQL"]
async fn keep_postgresql_preserves_confirmed_fingerprint_and_approves_one_rewrite() {
    let (pool, admin, contest, team, conflict, previous, observed) = fixture().await;
    let mut invalid = observed.clone();
    invalid.status = "UNKNOWN".into();
    sqlx::query("UPDATE sheets_conflicts SET observed_projection = $2 WHERE id = $1")
        .bind(conflict)
        .bind(json!(invalid))
        .execute(&pool)
        .await
        .unwrap();
    let detail = checkin_conflicts::detail(&pool, conflict)
        .await
        .unwrap()
        .unwrap();
    assert!(!detail.can_apply_manual);
    let unsafe_result = checkin_conflicts::resolve_with_observed(
        &pool,
        conflict,
        admin,
        &request("apply_manual", &invalid),
        &invalid,
    )
    .await
    .unwrap_err();
    assert_eq!(unsafe_result.0, StatusCode::UNPROCESSABLE_ENTITY);
    let accepted = checkin_conflicts::resolve_with_observed(
        &pool,
        conflict,
        admin,
        &request("keep_postgresql", &invalid),
        &invalid,
    )
    .await
    .unwrap();
    assert_eq!(accepted.registration_version, 1);
    let state: (String,serde_json::Value,serde_json::Value) = sqlx::query_as("SELECT state, last_delivered_projection, approved_observed_projection FROM sheets_outbox WHERE team_id = $1")
        .bind(team).fetch_one(&pool).await.unwrap();
    assert_eq!(state.0, "pending");
    assert_eq!(state.1, json!(previous));
    assert_eq!(state.2, json!(invalid));
    let resolution: (String, Uuid) = sqlx::query_as(
        "SELECT resolution_action, resolved_by_admin_id FROM sheets_conflicts WHERE id = $1",
    )
    .bind(conflict)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(resolution, ("keep_postgresql".into(), admin));
    cleanup(&pool, contest, admin).await;
}
