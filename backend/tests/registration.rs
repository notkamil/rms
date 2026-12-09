use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    app_with_dev_token, change_feed,
    checkin_outbox::process_one_google,
    migrate,
    registration::{ConfirmRegistration, RegistrationResult, confirm},
    registration_domain::{AbsenceReason, ChangeKind, ParticipantChangeInput},
    team_store::snapshot,
};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

async fn count(pool: &PgPool, table: &str, column: &str, id: Uuid) -> i64 {
    let query = format!("SELECT count(*) AS n FROM {table} WHERE {column} = $1");
    sqlx::query(&query)
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
        .get("n")
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn registration_receipt_audit_and_outbox_commit_together() {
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
    let sheet_id = format!("TEST_{}", contest_id.simple());
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Registration test')")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO teams (id, contest_id, number, organizer_comment, source_revision) VALUES ($1, $2, '007', 'Bring consent', 1)")
        .bind(team_id).bind(contest_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1, $2, 0, $3, $4)")
        .bind(contest_id)
        .bind(&sheet_id)
        .bind(format!("https://docs.google.com/spreadsheets/d/{sheet_id}/edit?gid=0"))
        .bind(serde_json::json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":["TRD"]}))
        .execute(&pool).await.unwrap();

    let request = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(Uuid::new_v4()),
        source_revision: 1,
        base_version: 0,
        organizer_comment_ack: false,
        participant_changes: vec![],
        free_comment: String::new(),
        received_materials: vec![],
    };
    sqlx::query("INSERT INTO registrar_installations (id, display_name, secret_hash, public_code) VALUES ($1,'Registration test',$2,'9542')")
        .bind(request.installation_id).bind(format!("{:064x}", request.installation_id.unwrap().as_u128()))
        .execute(&pool).await.unwrap();
    let rejected = confirm(&pool, contest_id, team_id, &request).await.unwrap();
    assert_eq!(
        rejected.reason.as_deref(),
        Some("organizer_comment_ack_required")
    );
    assert_eq!(count(&pool, "registrations", "team_id", team_id).await, 0);
    assert_eq!(
        count(
            &pool,
            "client_operations",
            "operation_id",
            request.operation_id
        )
        .await,
        1
    );

    let accepted_request = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        organizer_comment_ack: true,
        ..request.clone()
    };
    let route = format!("/api/dev/contests/{contest_id}/teams/{team_id}/registrations");
    let request_body = serde_json::to_vec(&accepted_request).unwrap();
    let unauthorized = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&route)
                .header("content-type", "application/json")
                .body(Body::from(request_body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let response = app_with_dev_token(pool.clone(), Some("test-token".into()))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&route)
                .header("content-type", "application/json")
                .header("authorization", "Bearer test-token")
                .body(Body::from(request_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let accepted: RegistrationResult =
        serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(accepted.outcome, "accepted");
    assert_eq!(accepted.status.as_deref(), Some("REGISTRED"));
    assert_eq!(count(&pool, "registrations", "team_id", team_id).await, 1);
    assert_eq!(
        count(
            &pool,
            "registration_audit",
            "operation_id",
            accepted_request.operation_id
        )
        .await,
        1
    );
    assert_eq!(count(&pool, "sheets_outbox", "team_id", team_id).await, 1);
    let first_page = change_feed::page(&pool, contest_id, 0, 1).await.unwrap();
    assert_eq!(first_page.events.len(), 1);
    assert_eq!(
        first_page.events[0].operation_id,
        Some(request.operation_id)
    );
    assert_eq!(first_page.events[0].outcome, "rejected");
    assert!(first_page.has_more);
    let second_page = change_feed::page(&pool, contest_id, first_page.next_after, 1)
        .await
        .unwrap();
    assert_eq!(second_page.events.len(), 1);
    assert_eq!(
        second_page.events[0].operation_id,
        Some(accepted_request.operation_id)
    );
    assert_eq!(second_page.events[0].outcome, "accepted");
    assert!(!second_page.has_more);
    assert_eq!(
        confirm(&pool, contest_id, team_id, &accepted_request)
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(
        count(
            &pool,
            "registration_audit",
            "operation_id",
            accepted_request.operation_id
        )
        .await,
        1
    );
    assert_eq!(
        change_feed::page(&pool, contest_id, 0, 100)
            .await
            .unwrap()
            .events
            .len(),
        2
    );
    let reused = ConfirmRegistration {
        organizer_comment_ack: false,
        ..accepted_request.clone()
    };
    assert_eq!(
        confirm(&pool, contest_id, team_id, &reused)
            .await
            .unwrap()
            .reason
            .as_deref(),
        Some("operation_id_reused")
    );
    let second = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..accepted_request.clone()
    };
    assert_eq!(
        confirm(&pool, contest_id, team_id, &second)
            .await
            .unwrap()
            .outcome,
        "conflict"
    );

    // A Sheets adapter error must leave the committed registration and outbox available for retry.
    assert!(
        process_one_google(&pool, &sheet_id, "/nonexistent/service-account.json")
            .await
            .unwrap()
    );
    let outbox = sqlx::query("SELECT state, attempts FROM sheets_outbox WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(outbox.get::<String, _>("state"), "pending");
    assert_eq!(outbox.get::<i32, _>("attempts"), 1);
    assert_eq!(count(&pool, "registrations", "team_id", team_id).await, 1);
    let team_snapshot = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(
        team_snapshot.teams[0].registration_id,
        accepted.registration_id
    );
    assert_eq!(
        team_snapshot.teams[0].sheets_state.as_deref(),
        Some("pending")
    );

    let changed_team_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1, $2, '058', 1)",
    )
    .bind(changed_team_id)
    .bind(contest_id)
    .execute(&pool)
    .await
    .unwrap();
    for (slot_no, name) in [(1_i16, "Ada Mercer"), (2, "Leo Voss")] {
        sqlx::query("INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1, $2, $3)")
            .bind(changed_team_id)
            .bind(slot_no)
            .bind(name)
            .execute(&pool)
            .await
            .unwrap();
    }
    let invalid_request = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        participant_changes: vec![ParticipantChangeInput {
            slot_no: 3,
            kind: ChangeKind::Absent,
            absence_reason_code: Some(AbsenceReason::Unknown),
            absence_reason_details: None,
            absence_reason_text: None,
            replacement_reason_text: None,
            replacement_name: None,
            replacement_surname: None,
        }],
        ..request.clone()
    };
    let invalid = confirm(&pool, contest_id, changed_team_id, &invalid_request)
        .await
        .unwrap();
    assert_eq!(invalid.reason.as_deref(), Some("empty_slot_change"));
    assert_eq!(
        count(&pool, "registrations", "team_id", changed_team_id).await,
        0
    );
    let changed_request = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: request.installation_id,
        source_revision: 1,
        base_version: 0,
        organizer_comment_ack: false,
        participant_changes: vec![
            ParticipantChangeInput {
                slot_no: 2,
                kind: ChangeKind::Replacement,
                absence_reason_code: None,
                absence_reason_details: None,
                absence_reason_text: None,
                replacement_reason_text: None,
                replacement_name: None,
                replacement_surname: Some("Park".into()),
            },
            ParticipantChangeInput {
                slot_no: 1,
                kind: ChangeKind::Absent,
                absence_reason_code: Some(AbsenceReason::Ill),
                absence_reason_details: None,
                absence_reason_text: None,
                replacement_reason_text: None,
                replacement_name: None,
                replacement_surname: None,
            },
        ],
        free_comment: "Volunteer note".into(),
        received_materials: vec![],
    };
    let changed = confirm(&pool, contest_id, changed_team_id, &changed_request)
        .await
        .unwrap();
    assert_eq!(changed.status.as_deref(), Some("REG WITH COMM"));
    assert_eq!(
        count(
            &pool,
            "participant_changes",
            "registration_id",
            changed.registration_id.unwrap()
        )
        .await,
        2
    );
    let stored = sqlx::query("SELECT free_comment FROM registrations WHERE id = $1")
        .bind(changed.registration_id.unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored.get::<String, _>("free_comment"), "Volunteer note");
    let audit = sqlx::query("SELECT after_state FROM registration_audit WHERE operation_id = $1")
        .bind(changed_request.operation_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let after: serde_json::Value = audit.get("after_state");
    assert_eq!(
        after["comment"],
        "Not competing: Ada Mercer (Ill)\nReplacement: Leo Voss → Park\nVolunteer note"
    );
    assert_eq!(
        confirm(&pool, contest_id, changed_team_id, &changed_request)
            .await
            .unwrap(),
        changed
    );
    let duplicate = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..changed_request.clone()
    };
    assert_eq!(
        confirm(&pool, contest_id, changed_team_id, &duplicate)
            .await
            .unwrap()
            .status
            .as_deref(),
        Some("REG WITH COMM")
    );
    assert!(
        process_one_google(&pool, &sheet_id, "/nonexistent/service-account.json")
            .await
            .unwrap()
    );
    let changed_outbox =
        sqlx::query("SELECT state, attempts FROM sheets_outbox WHERE team_id = $1")
            .bind(changed_team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(changed_outbox.get::<String, _>("state"), "pending");
    assert_eq!(changed_outbox.get::<i32, _>("attempts"), 1);

    sqlx::query("DELETE FROM sync_conflicts WHERE team_id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM sheets_outbox WHERE team_id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registration_audit WHERE registration_id = $1")
        .bind(changed.registration_id.unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM participant_changes WHERE registration_id = $1")
        .bind(changed.registration_id.unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registrations WHERE team_id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM change_events WHERE team_id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM client_operations WHERE team_id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM team_slots WHERE team_id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM teams WHERE id = $1")
        .bind(changed_team_id)
        .execute(&pool)
        .await
        .unwrap();

    let comment_only_team_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1, $2, '059', 1)",
    )
    .bind(comment_only_team_id)
    .bind(contest_id)
    .execute(&pool)
    .await
    .unwrap();
    let comment_only_request = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        free_comment: "Comment only".into(),
        ..request.clone()
    };
    let comment_only = confirm(
        &pool,
        contest_id,
        comment_only_team_id,
        &comment_only_request,
    )
    .await
    .unwrap();
    assert_eq!(comment_only.status.as_deref(), Some("REG WITH COMM"));
    assert_eq!(
        count(
            &pool,
            "participant_changes",
            "registration_id",
            comment_only.registration_id.unwrap()
        )
        .await,
        0
    );
    let comment_audit =
        sqlx::query("SELECT after_state FROM registration_audit WHERE operation_id = $1")
            .bind(comment_only_request.operation_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let comment_after: serde_json::Value = comment_audit.get("after_state");
    assert_eq!(comment_after["comment"], "Comment only");
    sqlx::query("DELETE FROM sheets_outbox WHERE team_id = $1")
        .bind(comment_only_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registration_audit WHERE registration_id = $1")
        .bind(comment_only.registration_id.unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registrations WHERE team_id = $1")
        .bind(comment_only_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM change_events WHERE team_id = $1")
        .bind(comment_only_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM client_operations WHERE team_id = $1")
        .bind(comment_only_team_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM teams WHERE id = $1")
        .bind(comment_only_team_id)
        .execute(&pool)
        .await
        .unwrap();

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
        .bind(accepted.registration_id.unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registrations WHERE team_id = $1")
        .bind(team_id)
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
    sqlx::query("DELETE FROM contests WHERE id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM registrar_installations WHERE id = $1")
        .bind(request.installation_id)
        .execute(&pool)
        .await
        .unwrap();
}
