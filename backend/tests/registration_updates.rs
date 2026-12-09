use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    app_with_dev_token, migrate,
    registration::{ConfirmRegistration, RegistrationResult, confirm},
    registration_domain::{AbsenceReason, ChangeKind, ParticipantChangeInput},
    registration_update::{UpdateKind, UpdateRegistration, update},
    team_store::snapshot,
};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

async fn count(pool: &PgPool, table: &str, column: &str, id: Uuid) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE {column} = $1"))
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn late_materials_and_edit_are_versioned_audited_and_do_not_create_a_second_registration() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();

    let contest_id = Uuid::new_v4();
    let team_id = Uuid::new_v4();
    let installation_id = Uuid::new_v4();
    sqlx::query("INSERT INTO registrar_installations (id, display_name, secret_hash, public_code) VALUES ($1,'Update test',$2,'9541')")
        .bind(installation_id).bind(format!("{:064x}", installation_id.as_u128()))
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Material update test')")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1, $2, '071', 1)",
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
        .bind(serde_json::json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":["TRD","DICT"]}))
        .execute(&pool).await.unwrap();
    for (sort_order, key) in [(0, "TRD"), (1, "DICT")] {
        sqlx::query("INSERT INTO material_types (id, contest_id, key, display_name, sort_order) VALUES ($1,$2,$3,$3,$4)")
            .bind(Uuid::new_v4()).bind(contest_id).bind(key).bind(sort_order)
            .execute(&pool).await.unwrap();
    }
    let first = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation_id),
        source_revision: 1,
        base_version: 0,
        organizer_comment_ack: false,
        participant_changes: vec![ParticipantChangeInput {
            slot_no: 1,
            kind: ChangeKind::Absent,
            absence_reason_code: Some(AbsenceReason::Ill),
            absence_reason_details: None,
            absence_reason_text: None,
            replacement_reason_text: None,
            replacement_name: None,
            replacement_surname: None,
        }],
        free_comment: "Need follow-up".into(),
        received_materials: vec!["DICT".into()],
    };
    let foreign_material = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        received_materials: vec!["OTHER_CONTEST".into()],
        ..first.clone()
    };
    let rejected = confirm(&pool, contest_id, team_id, &foreign_material)
        .await
        .unwrap();
    assert_eq!(rejected.reason.as_deref(), Some("invalid_material_type"));
    assert_eq!(count(&pool, "registrations", "team_id", team_id).await, 0);
    let registered = confirm(&pool, contest_id, team_id, &first).await.unwrap();
    assert_eq!(registered.outcome, "accepted");
    assert_eq!(registered.status.as_deref(), Some("REG WITH COMM"));
    let registration_id = registered.registration_id.unwrap();
    let current = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(current.material_types.len(), 2);
    assert_eq!(current.teams[0].received_materials, ["DICT"]);
    assert_eq!(current.teams[0].participant_changes.len(), 1);

    let late = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation_id),
        base_version: 1,
        source_revision: None,
        participant_changes: vec![],
        free_comment: String::new(),
        received_materials: vec!["TRD".into()],
    };
    let late_route =
        format!("/api/dev/contests/{contest_id}/teams/{team_id}/registrations/materials");
    let body = serde_json::to_vec(&late).unwrap();
    let unauthorized = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&late_route)
                .header("content-type", "application/json")
                .body(Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let http_result = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&late_route)
                .header("content-type", "application/json")
                .header("authorization", "Bearer test-token")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(http_result.status(), StatusCode::OK);
    let accepted: RegistrationResult =
        serde_json::from_slice(&to_bytes(http_result.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(accepted.outcome, "accepted");
    assert_eq!(accepted.version, Some(2));
    assert_eq!(accepted.status.as_deref(), Some("REG WITH COMM"));
    assert_eq!(
        update(
            &pool,
            contest_id,
            team_id,
            UpdateKind::ReceiveMaterials,
            &late
        )
        .await
        .unwrap(),
        accepted
    );
    assert_eq!(count(&pool, "registrations", "team_id", team_id).await, 1);
    assert_eq!(
        count(
            &pool,
            "registration_audit",
            "registration_id",
            registration_id
        )
        .await,
        2
    );
    let after_late = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(after_late.teams[0].registration_version, Some(2));
    assert_eq!(after_late.teams[0].received_materials, ["TRD", "DICT"]);

    let invalid = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        base_version: 2,
        received_materials: vec!["OTHER_CONTEST".into()],
        ..late.clone()
    };
    assert_eq!(
        update(
            &pool,
            contest_id,
            team_id,
            UpdateKind::ReceiveMaterials,
            &invalid
        )
        .await
        .unwrap()
        .reason
        .as_deref(),
        Some("invalid_material_type")
    );

    let edit = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation_id),
        base_version: 2,
        source_revision: Some(1),
        participant_changes: vec![],
        free_comment: String::new(),
        received_materials: vec!["TRD".into()],
    };
    let edit_route = format!("/api/dev/contests/{contest_id}/teams/{team_id}/registrations/edit");
    let http_edit = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&edit_route)
                .header("content-type", "application/json")
                .header("authorization", "Bearer test-token")
                .body(Body::from(serde_json::to_vec(&edit).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(http_edit.status(), StatusCode::OK);
    let edited: RegistrationResult =
        serde_json::from_slice(&to_bytes(http_edit.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(edited.outcome, "accepted");
    assert_eq!(edited.version, Some(3));
    assert_eq!(edited.status.as_deref(), Some("REGISTRED"));
    assert_eq!(
        update(&pool, contest_id, team_id, UpdateKind::Edit, &edit)
            .await
            .unwrap(),
        edited
    );
    let edit_audit = sqlx::query(
        "SELECT before_state, after_state FROM registration_audit WHERE operation_id = $1",
    )
    .bind(edit.operation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let before: serde_json::Value = edit_audit.get("before_state");
    let after: serde_json::Value = edit_audit.get("after_state");
    assert_eq!(before["status"], "REG WITH COMM");
    assert_eq!(after["status"], "REGISTRED");
    assert_eq!(after["comment"], "");
    assert_eq!(
        count(
            &pool,
            "participant_changes",
            "registration_id",
            registration_id
        )
        .await,
        1
    );
    let active: bool =
        sqlx::query("SELECT active FROM participant_changes WHERE registration_id = $1")
            .bind(registration_id)
            .fetch_one(&pool)
            .await
            .unwrap()
            .get("active");
    assert!(!active);
    let state = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert!(state.teams[0].participant_changes.is_empty());
    assert_eq!(state.teams[0].received_materials, ["TRD"]);
    assert_eq!(
        count(
            &pool,
            "registration_audit",
            "registration_id",
            registration_id
        )
        .await,
        3
    );
    let outbox = sqlx::query("SELECT desired_version, state FROM sheets_outbox WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(outbox.get::<i64, _>("desired_version"), 3);
    assert_eq!(outbox.get::<String, _>("state"), "pending");

    let clear_materials = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation_id),
        base_version: 3,
        source_revision: None,
        participant_changes: vec![],
        free_comment: String::new(),
        received_materials: vec![],
    };
    let clear_route =
        format!("/api/dev/contests/{contest_id}/teams/{team_id}/registrations/materials/update");
    let clear_response = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&clear_route)
                .header("content-type", "application/json")
                .header("authorization", "Bearer test-token")
                .body(Body::from(serde_json::to_vec(&clear_materials).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(clear_response.status(), StatusCode::OK);
    let cleared: RegistrationResult =
        serde_json::from_slice(&to_bytes(clear_response.into_body(), 100_000).await.unwrap())
            .unwrap();
    assert_eq!(cleared.outcome, "accepted");
    assert_eq!(cleared.version, Some(4));
    assert!(
        snapshot(&pool, contest_id).await.unwrap().unwrap().teams[0]
            .received_materials
            .is_empty()
    );
    assert_eq!(
        update(
            &pool,
            contest_id,
            team_id,
            UpdateKind::SetMaterials,
            &clear_materials
        )
        .await
        .unwrap(),
        cleared
    );

    let comment = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation_id),
        base_version: 4,
        source_revision: None,
        participant_changes: vec![],
        free_comment: "General note only".into(),
        received_materials: vec![],
    };
    let comment_route =
        format!("/api/dev/contests/{contest_id}/teams/{team_id}/registrations/comment");
    let comment_response = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&comment_route)
                .header("content-type", "application/json")
                .header("authorization", "Bearer test-token")
                .body(Body::from(serde_json::to_vec(&comment).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(comment_response.status(), StatusCode::OK);
    let comment_result: RegistrationResult = serde_json::from_slice(
        &to_bytes(comment_response.into_body(), 100_000)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(comment_result.outcome, "accepted");
    assert_eq!(comment_result.version, Some(5));
    assert_eq!(comment_result.status.as_deref(), Some("REG WITH COMM"));
    let current = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(current.teams[0].free_comment, "General note only");
    assert!(current.teams[0].participant_changes.is_empty());
    assert_eq!(
        update(
            &pool,
            contest_id,
            team_id,
            UpdateKind::EditComment,
            &comment
        )
        .await
        .unwrap(),
        comment_result
    );

    let reason_edit = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(installation_id),
        base_version: 5,
        source_revision: Some(1),
        participant_changes: vec![ParticipantChangeInput {
            slot_no: 1,
            kind: ChangeKind::Absent,
            absence_reason_code: None,
            absence_reason_details: None,
            absence_reason_text: Some("Travel delay".into()),
            replacement_reason_text: None,
            replacement_name: None,
            replacement_surname: None,
        }],
        free_comment: "General note only".into(),
        received_materials: vec![],
    };
    let edited_reason = update(&pool, contest_id, team_id, UpdateKind::Edit, &reason_edit)
        .await
        .unwrap();
    assert_eq!(edited_reason.outcome, "accepted");
    assert_eq!(edited_reason.version, Some(6));
    let after_reason = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(
        after_reason.teams[0].participant_changes[0]
            .absence_reason_text
            .as_deref(),
        Some("Travel delay")
    );
    let reason_audit: serde_json::Value =
        sqlx::query_scalar("SELECT after_state FROM registration_audit WHERE operation_id = $1")
            .bind(reason_edit.operation_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        reason_audit["comment"],
        "Not competing: Ada Mercer (Travel delay)\nGeneral note only"
    );

    let duplicate = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..first.clone()
    };
    let duplicate_result = confirm(&pool, contest_id, team_id, &duplicate)
        .await
        .unwrap();
    assert_eq!(duplicate_result.outcome, "conflict");
    assert_eq!(duplicate_result.status.as_deref(), Some("REG WITH COMM"));
    assert!(duplicate_result.conflict_id.is_some());

    sqlx::query("DELETE FROM sync_conflicts WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("DELETE FROM sheets_outbox WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registration_audit WHERE registration_id = $1")
        .bind(registration_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registration_materials WHERE registration_id = $1")
        .bind(registration_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM participant_changes WHERE registration_id = $1")
        .bind(registration_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registrations WHERE id = $1")
        .bind(registration_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM change_events WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM client_operations WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM team_slots WHERE team_id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM teams WHERE id = $1")
        .bind(team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM checkin_bindings WHERE contest_id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM material_types WHERE contest_id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM contests WHERE id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
}
