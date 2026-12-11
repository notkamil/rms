use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    admin_auth::bootstrap_admin,
    migrate, operation_intake,
    registration::{self, ConfirmRegistration},
    registration_conflicts::{self, RegistrationSnapshot, ResolutionRequest},
    registration_domain::{ChangeKind, ParticipantChangeInput},
    registration_update::{self, UpdateKind, UpdateRegistration},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

async fn disposable_pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        database_name.ends_with("_test"),
        "test must use disposable database"
    );
    migrate(&pool).await.unwrap();
    pool
}

async fn fixture(pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid, Uuid, Uuid) {
    let suffix = Uuid::new_v4().simple().to_string();
    let admin = bootstrap_admin(
        pool,
        &format!("conflict-{suffix}"),
        "correct horse battery staple",
    )
    .await
    .unwrap();
    let contest = Uuid::new_v4();
    let first_team = Uuid::new_v4();
    let other_team = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Conflict test')")
        .bind(contest)
        .execute(pool)
        .await
        .unwrap();
    for (team, number) in [(first_team, "007"), (other_team, "008")] {
        sqlx::query(
            "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,$3,1)",
        )
        .bind(team)
        .bind(contest)
        .bind(number)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1,1,'Ada Mercer')",
        )
        .bind(team)
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(contest).bind(format!("TEST_{}", contest.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .bind(json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":[]}))
        .execute(pool).await.unwrap();
    let mut installations = Vec::new();
    for (name, code) in [("First", "9411"), ("Second", "9412")] {
        let id = Uuid::new_v4();
        let secret_hash = format!("{:x}", Sha256::digest(secret(id).as_bytes()));
        sqlx::query("INSERT INTO registrar_installations (id, display_name, secret_hash, public_code) VALUES ($1,$2,$3,$4)")
            .bind(id).bind(name).bind(secret_hash).bind(code).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO contest_access_grants (id, installation_id, contest_id, granted_by) VALUES ($1,$2,$3,$4)")
            .bind(Uuid::new_v4()).bind(id).bind(contest).bind(admin).execute(pool).await.unwrap();
        installations.push(id);
    }
    (
        contest,
        first_team,
        other_team,
        installations[0],
        installations[1],
        admin,
    )
}

fn snapshot(version: i64, comment: &str) -> RegistrationSnapshot {
    RegistrationSnapshot {
        version,
        source_revision: 1,
        participant_changes: Vec::new(),
        free_comment: comment.into(),
        received_materials: Vec::new(),
    }
}

fn secret(id: Uuid) -> String {
    id.simple().to_string().repeat(2)
}

fn confirm(installation: Uuid, comment: &str) -> ConfirmRegistration {
    ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation),
        source_revision: 1,
        base_version: 0,
        organizer_comment_ack: true,
        participant_changes: Vec::new(),
        free_comment: comment.into(),
        received_materials: Vec::new(),
    }
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to disposable PostgreSQL"]
async fn conflict_snapshots_resolution_and_team_queue_isolation() {
    let pool = disposable_pool().await;
    let (contest, team, other_team, first, second, admin) = fixture(&pool).await;
    let first_request = confirm(first, "First note");
    let first_result = registration::confirm_with_snapshots(
        &pool,
        contest,
        team,
        &first_request,
        true,
        Some(snapshot(0, "")),
        Some(snapshot(1, "First note")),
    )
    .await
    .unwrap();
    assert_eq!(first_result.outcome, "accepted");

    let second_request = confirm(second, "Second note");
    let second_operation = operation_intake::IntakeRequest {
        operation_id: second_request.operation_id,
        installation_id: second,
        team_id: team,
        kind: "registration.confirm".into(),
        payload: json!({"operation_id":second_request.operation_id,"installation_id":second,
            "source_revision":1,"base_version":0,"organizer_comment_ack":true,
            "participant_changes":[],"free_comment":"Second note","received_materials":[],
            "before_snapshot":snapshot(0, ""),"after_snapshot":snapshot(1, "Second note")}),
    };
    operation_intake::enqueue(&pool, contest, &second_operation)
        .await
        .unwrap();
    assert!(operation_intake::process_one(&pool).await.unwrap());
    let second_receipt = operation_intake::status(&pool, second, second_request.operation_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second_receipt.state, "conflict");
    let second_result = second_receipt.result.unwrap();
    assert_eq!(second_result.outcome, "conflict");
    let conflict_id = second_result.conflict_id.expect("persisted conflict ID");
    let detail = registration_conflicts::detail(&pool, conflict_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.operation_id, second_request.operation_id);
    assert_eq!(detail.base_snapshot, snapshot(0, ""));
    assert_eq!(detail.current_snapshot, snapshot(1, "First note"));
    assert_eq!(detail.proposed_snapshot, snapshot(1, "Second note"));
    assert_eq!(detail.author.name, "Second#9412");
    assert_eq!(detail.current_author.unwrap().name, "First#9411");
    assert_eq!(detail.source_context.slots.len(), 3);
    let third = registration::confirm(&pool, contest, team, &confirm(first, "Third note"))
        .await
        .unwrap();
    assert_eq!(third.reason.as_deref(), Some("team_conflict_unresolved"));
    assert_eq!(third.conflict_id, None);
    let app = icpc_check_in_backend::app(pool.clone());
    sqlx::query("UPDATE contest_access_grants SET permissions=ARRAY['hall_admission'] WHERE installation_id=$1")
        .bind(second).execute(&pool).await.unwrap();
    let detail_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/contests/{contest}/conflicts/{conflict_id}"))
                .header("Authorization", format!("Bearer {}", secret(second)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail_response.status(), StatusCode::OK);
    let detail_json: serde_json::Value = serde_json::from_slice(
        &to_bytes(detail_response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(detail_json["base_snapshot"]["version"], 0);
    assert_eq!(
        detail_json["source_context"]["slots"],
        json!(["Ada Mercer", null, null])
    );
    let forbidden = ResolutionRequest {
        operation_id: Uuid::new_v4(),
        installation_id: Some(second),
        expected_current_version: 1,
        chosen_snapshot: snapshot(1, "Second note"),
    };
    for suffix in ["", "/resolve"] {
        let denied = app
            .clone()
            .oneshot(
                Request::post(format!(
                    "/api/contests/{contest}/conflicts/{conflict_id}{suffix}"
                ))
                .header("Authorization", format!("Bearer {}", secret(second)))
                .header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_string(&forbidden).unwrap()))
                .unwrap(),
            )
            .await
            .unwrap();
        let result: serde_json::Value =
            serde_json::from_slice(&to_bytes(denied.into_body(), 100_000).await.unwrap()).unwrap();
        assert_eq!(result["reason"], "permission_denied");
    }
    assert!(
        registration_conflicts::detail(&pool, conflict_id)
            .await
            .unwrap()
            .unwrap()
            .resolved_at
            .is_none()
    );
    sqlx::query("UPDATE contest_access_grants SET permissions=ARRAY['registration','hall_admission'] WHERE installation_id=$1")
        .bind(second).execute(&pool).await.unwrap();
    let stale_resolution = ResolutionRequest {
        operation_id: Uuid::new_v4(),
        installation_id: Some(second),
        expected_current_version: 0,
        chosen_snapshot: snapshot(1, "Second note"),
    };
    let stale_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/contests/{contest}/conflicts/{conflict_id}/resolve"
                ))
                .header("Authorization", format!("Bearer {}", secret(second)))
                .header("Content-Type", "application/json")
                .body(Body::from(
                    serde_json::to_string(&stale_resolution).unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale_response.status(), StatusCode::CONFLICT);
    let stale_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(stale_response.into_body(), 100_000).await.unwrap())
            .unwrap();
    assert_eq!(stale_json["reason"], "base_version_mismatch");
    assert!(
        registration_conflicts::detail(&pool, conflict_id)
            .await
            .unwrap()
            .unwrap()
            .resolved_at
            .is_none()
    );

    let blocked_operation = Uuid::new_v4();
    let queued = operation_intake::IntakeRequest {
        operation_id: blocked_operation,
        installation_id: second,
        team_id: team,
        kind: "registration.edit".into(),
        payload: json!({"operation_id":blocked_operation,"installation_id":second,
            "base_version":2,"source_revision":1,"participant_changes":[],
            "free_comment":"After resolve","received_materials":[]}),
    };
    assert_eq!(
        operation_intake::enqueue(&pool, contest, &queued)
            .await
            .unwrap()
            .state,
        "queued"
    );
    let other_request = confirm(first, "Other team");
    let other = operation_intake::IntakeRequest {
        operation_id: other_request.operation_id,
        installation_id: first,
        team_id: other_team,
        kind: "registration.confirm".into(),
        payload: serde_json::to_value(&other_request).unwrap(),
    };
    operation_intake::enqueue(&pool, contest, &other)
        .await
        .unwrap();
    assert!(operation_intake::process_one(&pool).await.unwrap());
    assert_eq!(
        operation_intake::status(&pool, first, other_request.operation_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "accepted"
    );
    assert_eq!(
        operation_intake::status(&pool, second, blocked_operation)
            .await
            .unwrap()
            .unwrap()
            .state,
        "queued"
    );

    let badge_sheet = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(badge_sheet).bind(format!("TEST_{}", badge_sheet.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_BADGES/edit?gid=0")
        .bind(json!({})).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex) VALUES ($1,$2,'Contestant','#B72D20')")
        .bind(Uuid::new_v4()).bind(badge_sheet).execute(&pool).await.unwrap();
    sqlx::query("UPDATE contests SET badge_sheet_id = $2, replacement_badge_category = 'Contestant' WHERE id = $1")
        .bind(contest).bind(badge_sheet).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO material_types (id, contest_id, key, display_name) VALUES ($1,$2,'pack','Pack')")
        .bind(Uuid::new_v4()).bind(contest).execute(&pool).await.unwrap();
    let mut chosen = snapshot(1, "Second note");
    chosen.received_materials = vec!["pack".into()];
    chosen.participant_changes = vec![ParticipantChangeInput {
        slot_no: 1,
        kind: ChangeKind::Replacement,
        absence_reason_code: None,
        absence_reason_details: None,
        replacement_name: Some("Grace".into()),
        replacement_surname: Some("Hopper".into()),
        absence_reason_text: None,
        replacement_reason_text: Some("Approved".into()),
    }];
    let resolution = ResolutionRequest {
        operation_id: Uuid::new_v4(),
        installation_id: None,
        expected_current_version: 1,
        chosen_snapshot: chosen.clone(),
    };
    let mut invalid = resolution.clone();
    invalid.operation_id = Uuid::new_v4();
    invalid.chosen_snapshot.version = -1;
    let invalid_result = registration_update::resolve_conflict(
        &pool,
        contest,
        conflict_id,
        &invalid,
        "admin",
        admin,
    )
    .await
    .unwrap();
    assert_eq!(invalid_result.outcome, "rejected");
    assert_eq!(
        invalid_result.reason.as_deref(),
        Some("invalid_snapshot_version")
    );
    let invalid_saved: i64 =
        sqlx::query_scalar("SELECT count(*) FROM client_operations WHERE operation_id = $1")
            .bind(invalid.operation_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(invalid_saved, 1);
    let result = registration_update::resolve_conflict(
        &pool,
        contest,
        conflict_id,
        &resolution,
        "admin",
        admin,
    )
    .await
    .unwrap();
    assert_eq!(result.outcome, "accepted");
    assert_eq!(result.version, Some(2));
    let replay = registration_update::resolve_conflict(
        &pool,
        contest,
        conflict_id,
        &resolution,
        "admin",
        admin,
    )
    .await
    .unwrap();
    assert_eq!(replay.outcome, "accepted");
    assert_eq!(replay.version, Some(2));
    let actor: Option<Uuid> =
        sqlx::query_scalar("SELECT actor_admin_id FROM client_operations WHERE operation_id = $1")
            .bind(resolution.operation_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(actor, Some(admin));
    let stored_resolution: serde_json::Value =
        sqlx::query_scalar("SELECT resolution FROM sync_conflicts WHERE id = $1")
            .bind(conflict_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored_resolution["free_comment"], "Second note");
    assert_eq!(stored_resolution["version"], 2);
    assert_eq!(stored_resolution["received_materials"], json!(["pack"]));
    assert_eq!(
        stored_resolution["participant_changes"][0]["replacement_name"],
        "Grace"
    );
    let material_actor: (Option<Uuid>, Option<Uuid>) = sqlx::query_as("SELECT updated_by, updated_by_admin_id FROM registration_materials rm JOIN registrations r ON r.id = rm.registration_id WHERE r.team_id = $1")
        .bind(team).fetch_one(&pool).await.unwrap();
    assert_eq!(material_actor, (None, Some(admin)));
    let badge_actor: (Option<Uuid>, Option<Uuid>) = sqlx::query_as("SELECT created_by, a.actor_admin_id FROM badge_requests r JOIN badge_request_audit a ON a.badge_request_id = r.id WHERE r.contest_id = $1 AND a.action = 'created'")
        .bind(contest).fetch_one(&pool).await.unwrap();
    assert_eq!(badge_actor, (None, Some(admin)));

    let later = ResolutionRequest {
        operation_id: Uuid::new_v4(),
        installation_id: Some(second),
        expected_current_version: 1,
        chosen_snapshot: chosen,
    };
    let later_result = registration_update::resolve_conflict(
        &pool,
        contest,
        conflict_id,
        &later,
        "registrar",
        second,
    )
    .await
    .unwrap();
    assert_eq!(later_result.outcome, "rejected");
    assert_eq!(
        later_result.reason.as_deref(),
        Some("conflict_already_resolved")
    );
    let attempted_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM client_operations WHERE operation_id IN ($1,$2)")
            .bind(resolution.operation_id)
            .bind(later.operation_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attempted_count, 2);
    let http_later = ResolutionRequest {
        operation_id: Uuid::new_v4(),
        installation_id: Some(second),
        expected_current_version: 1,
        chosen_snapshot: snapshot(1, "Second note"),
    };
    let post_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/contests/{contest}/conflicts/{conflict_id}"))
                .header("Authorization", format!("Bearer {}", secret(second)))
                .header("Content-Type", "application/json")
                .body(Body::from(serde_json::to_string(&http_later).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(post_response.status(), StatusCode::CONFLICT);
    let rejected_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(post_response.into_body(), 100_000).await.unwrap())
            .unwrap();
    assert_eq!(rejected_json["reason"], "conflict_already_resolved");

    assert!(operation_intake::process_one(&pool).await.unwrap());
    assert_eq!(
        operation_intake::status(&pool, second, blocked_operation)
            .await
            .unwrap()
            .unwrap()
            .state,
        "accepted"
    );
    let original_receipt = operation_intake::status(&pool, second, second_request.operation_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original_receipt.state, "conflict");
    assert_eq!(
        original_receipt.result.unwrap().conflict_id,
        Some(conflict_id)
    );
    let original: serde_json::Value = sqlx::query_scalar(
        "SELECT response_payload FROM client_operations WHERE operation_id = $1",
    )
    .bind(second_request.operation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(original["conflict_id"], conflict_id.to_string());

    let before = snapshot(3, "Stale note");
    let after = snapshot(4, "Fresh note");
    let edit = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(first),
        base_version: 3,
        source_revision: Some(1),
        participant_changes: Vec::new(),
        free_comment: "Fresh note".into(),
        received_materials: Vec::new(),
    };
    let stale = registration_update::update_with_snapshots(
        &pool,
        contest,
        team,
        UpdateKind::Edit,
        &edit,
        true,
        Some(before),
        Some(after),
    )
    .await
    .unwrap();
    assert_eq!(stale.outcome, "conflict");
    assert_eq!(stale.reason.as_deref(), Some("before_snapshot_mismatch"));
    assert!(stale.conflict_id.is_some());
}
