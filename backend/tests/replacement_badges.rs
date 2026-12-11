use icpc_check_in_backend::{
    badge_sheet_migration::default_mapping,
    migrate,
    registration::{ConfirmRegistration, confirm},
    registration_domain::{ChangeKind, ParticipantChangeInput},
    registration_update::{UpdateKind, UpdateRegistration, update},
    team_store::snapshot,
};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use uuid::Uuid;

fn replacement(name: &str) -> ParticipantChangeInput {
    ParticipantChangeInput {
        slot_no: 1,
        kind: ChangeKind::Replacement,
        absence_reason_code: None,
        absence_reason_details: None,
        absence_reason_text: None,
        replacement_reason_text: Some("Approved replacement".into()),
        replacement_name: Some(name.into()),
        replacement_surname: Some("Carter".into()),
    }
}

async fn team(pool: &PgPool, contest_id: Uuid, number: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO teams (id, contest_id, number, univ, name, source_revision) VALUES ($1,$2,$3,'Northbridge','Lights',1)")
        .bind(id).bind(contest_id).bind(number).execute(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1,1,'Original Member')",
    )
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn checkin_binding(pool: &PgPool, contest_id: Uuid) {
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,'https://example.invalid/test',$3)")
        .bind(contest_id).bind(format!("TEST_{}",contest_id.simple()))
        .bind(serde_json::json!({"number":"Number","univ":"Univ","team":"Team",
            "con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS",
            "registration_comment":"REG_COMMENT"}))
        .execute(pool).await.unwrap();
}

async fn count(pool: &PgPool, table: &str, column: &str, id: Uuid) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE {column} = $1"))
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn replacement_requests_are_atomic_versioned_and_idempotent() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let contest_id = Uuid::new_v4();
    let sheet_id = Uuid::new_v4();
    let actor_id = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,'https://example.invalid/test',$3)")
        .bind(sheet_id).bind(format!("TEST_{}",sheet_id.simple())).bind(default_mapping())
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex) VALUES ($1,$2,'Contestant','#B72D20')")
        .bind(Uuid::new_v4()).bind(sheet_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO contests (id,name,badge_sheet_id,replacement_badge_category) VALUES ($1,'Round A',$2,'Contestant')")
        .bind(contest_id).bind(sheet_id).execute(&pool).await.unwrap();
    checkin_binding(&pool, contest_id).await;
    sqlx::query(
        "INSERT INTO registrar_installations (id,display_name,secret_hash) VALUES ($1,'Alex',$2)",
    )
    .bind(actor_id)
    .bind(format!("{:064x}", actor_id.as_u128()))
    .execute(&pool)
    .await
    .unwrap();
    let team_id = team(&pool, contest_id, "007").await;
    let first = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(actor_id),
        source_revision: 1,
        base_version: 0,
        organizer_comment_ack: false,
        participant_changes: vec![replacement("Avery")],
        free_comment: String::new(),
        received_materials: vec![],
    };
    let result = confirm(&pool, contest_id, team_id, &first).await.unwrap();
    assert_eq!(result.outcome, "accepted");
    assert_eq!(
        confirm(&pool, contest_id, team_id, &first).await.unwrap(),
        result
    );
    assert_eq!(
        count(&pool, "badge_requests", "contest_id", contest_id).await,
        1
    );
    let original = sqlx::query("SELECT id, participant_change_id, number, name, status FROM badge_requests WHERE contest_id=$1")
        .bind(contest_id).fetch_one(&pool).await.unwrap();
    let original_id: Uuid = original.get("id");
    let original_change_id: Uuid = original.get("participant_change_id");
    assert_eq!(original.get::<String, _>("number"), "007");
    assert_eq!(original.get::<String, _>("name"), "Avery");
    assert_eq!(original.get::<String, _>("status"), "Pending");
    assert!(
        snapshot(&pool, contest_id)
            .await
            .unwrap()
            .unwrap()
            .automatic_badges_configured
    );

    let edit = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(actor_id),
        base_version: 1,
        source_revision: Some(1),
        participant_changes: vec![replacement("Robin")],
        free_comment: String::new(),
        received_materials: vec![],
    };
    let edited = update(&pool, contest_id, team_id, UpdateKind::Edit, &edit)
        .await
        .unwrap();
    assert_eq!(edited.outcome, "accepted");
    assert_eq!(
        update(&pool, contest_id, team_id, UpdateKind::Edit, &edit)
            .await
            .unwrap(),
        edited
    );
    assert_eq!(
        count(&pool, "badge_requests", "contest_id", contest_id).await,
        2
    );
    let old = sqlx::query("SELECT r.status,r.version,o.desired_version,o.state FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id=r.id WHERE r.id=$1")
        .bind(original_id).fetch_one(&pool).await.unwrap();
    assert_eq!(old.get::<String, _>("status"), "Cancelled");
    assert_eq!(old.get::<i64, _>("version"), 2);
    assert_eq!(old.get::<i64, _>("desired_version"), 2);
    assert_eq!(old.get::<String, _>("state"), "pending");
    let archived: bool = sqlx::query_scalar("SELECT active FROM participant_changes WHERE id=$1")
        .bind(original_change_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!archived);
    let next = sqlx::query(
        "SELECT id, participant_change_id, name FROM badge_requests WHERE contest_id=$1 AND id<>$2",
    )
    .bind(contest_id)
    .bind(original_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_ne!(
        next.get::<Uuid, _>("participant_change_id"),
        original_change_id
    );
    assert_eq!(next.get::<String, _>("name"), "Robin");
    let registration = icpc_check_in_backend::registration_snapshot::load(
        &mut pool.acquire().await.unwrap(),
        contest_id,
        team_id,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(registration.participant_changes.len(), 2);
    for (id, active, name) in [
        (original_change_id, false, "Avery"),
        (next.get::<Uuid, _>("participant_change_id"), true, "Robin"),
    ] {
        let change = registration
            .participant_changes
            .iter()
            .find(|c| c.id == id)
            .unwrap();
        assert_eq!((change.slot_no, change.active), (1, active));
        assert_eq!(change.replacement_name.as_deref(), Some(name));
    }
    let next_id: Uuid = next.get("id");
    sqlx::query("UPDATE badge_requests SET status='Printed', version=2 WHERE id=$1")
        .bind(next_id)
        .execute(&pool)
        .await
        .unwrap();

    let remove = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        base_version: 2,
        participant_changes: vec![],
        ..edit.clone()
    };
    assert_eq!(
        update(&pool, contest_id, team_id, UpdateKind::Edit, &remove)
            .await
            .unwrap()
            .outcome,
        "accepted"
    );
    assert_eq!(
        count(&pool, "badge_requests", "contest_id", contest_id).await,
        2
    );
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM badge_requests WHERE contest_id=$1 AND status='Pending'",
    )
    .bind(contest_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, 0);
    let history: i64 = sqlx::query_scalar("SELECT count(*) FROM badge_request_audit a JOIN badge_requests r ON r.id=a.badge_request_id WHERE r.contest_id=$1")
        .bind(contest_id).fetch_one(&pool).await.unwrap();
    assert_eq!(history, 3);
    let printed: String = sqlx::query_scalar("SELECT status FROM badge_requests WHERE id=$1")
        .bind(next_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(printed, "Printed");

    let accepted_team = team(&pool, contest_id, "009").await;
    let accepted_first = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..first.clone()
    };
    assert_eq!(
        confirm(&pool, contest_id, accepted_team, &accepted_first)
            .await
            .unwrap()
            .outcome,
        "accepted"
    );
    let accepted_id: Uuid =
        sqlx::query_scalar("SELECT id FROM badge_requests WHERE contest_id=$1 AND number='009'")
            .bind(contest_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("UPDATE badge_requests SET status='Accepted', version=2 WHERE id=$1")
        .bind(accepted_id)
        .execute(&pool)
        .await
        .unwrap();
    let accepted_remove = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(actor_id),
        base_version: 1,
        source_revision: Some(1),
        participant_changes: vec![],
        free_comment: String::new(),
        received_materials: vec![],
    };
    assert_eq!(
        update(
            &pool,
            contest_id,
            accepted_team,
            UpdateKind::Edit,
            &accepted_remove
        )
        .await
        .unwrap()
        .outcome,
        "accepted"
    );
    let accepted_status: String =
        sqlx::query_scalar("SELECT status FROM badge_requests WHERE id=$1")
            .bind(accepted_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(accepted_status, "Cancelled");

    let queued_team = team(&pool, contest_id, "011").await;
    let queued_first = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..first.clone()
    };
    assert_eq!(
        confirm(&pool, contest_id, queued_team, &queued_first)
            .await
            .unwrap()
            .outcome,
        "accepted"
    );
    let queued_id: Uuid =
        sqlx::query_scalar("SELECT id FROM badge_requests WHERE contest_id=$1 AND number='011'")
            .bind(contest_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("UPDATE badge_requests SET status='Accepted', observed_status='Pending', version=2 WHERE id=$1")
        .bind(queued_id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE badge_outbox SET desired_status='Accepted', desired_version=2, delivered_version=1, last_delivered_status='Pending', state='pending' WHERE badge_request_id=$1")
        .bind(queued_id).execute(&pool).await.unwrap();
    let queued_remove = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        installation_id: Some(actor_id),
        base_version: 1,
        source_revision: Some(1),
        participant_changes: vec![],
        free_comment: String::new(),
        received_materials: vec![],
    };
    assert_eq!(
        update(
            &pool,
            contest_id,
            queued_team,
            UpdateKind::Edit,
            &queued_remove
        )
        .await
        .unwrap()
        .outcome,
        "accepted"
    );
    let queued = sqlx::query("SELECT r.status,r.cancel_after_delivery,o.desired_status,o.desired_version FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id=r.id WHERE r.id=$1")
        .bind(queued_id).fetch_one(&pool).await.unwrap();
    assert_eq!(queued.get::<String, _>("status"), "Accepted");
    assert!(queued.get::<bool, _>("cancel_after_delivery"));
    assert_eq!(queued.get::<String, _>("desired_status"), "Accepted");
    assert_eq!(queued.get::<i64, _>("desired_version"), 2);
    let mut tx = pool.begin().await.unwrap();
    icpc_check_in_backend::replacement_badges::finish_queued_cancellation(
        &mut tx, queued_id, "Accepted",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let cancelled = sqlx::query("SELECT r.status,r.version,r.cancel_after_delivery,o.desired_status,o.desired_version,o.state FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id=r.id WHERE r.id=$1")
        .bind(queued_id).fetch_one(&pool).await.unwrap();
    assert_eq!(cancelled.get::<String, _>("status"), "Cancelled");
    assert_eq!(cancelled.get::<i64, _>("version"), 3);
    assert!(!cancelled.get::<bool, _>("cancel_after_delivery"));
    assert_eq!(cancelled.get::<String, _>("desired_status"), "Cancelled");
    assert_eq!(cancelled.get::<i64, _>("desired_version"), 3);
    assert_eq!(cancelled.get::<String, _>("state"), "pending");

    let printed_team = team(&pool, contest_id, "012").await;
    let printed_first = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..first.clone()
    };
    confirm(&pool, contest_id, printed_team, &printed_first)
        .await
        .unwrap();
    let printed_id: Uuid =
        sqlx::query_scalar("SELECT id FROM badge_requests WHERE contest_id=$1 AND number='012'")
            .bind(contest_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("UPDATE badge_requests SET status='Printed', observed_status='Pending', version=2 WHERE id=$1")
        .bind(printed_id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE badge_outbox SET desired_status='Printed', desired_version=2, delivered_version=1, last_delivered_status='Pending', state='pending' WHERE badge_request_id=$1")
        .bind(printed_id).execute(&pool).await.unwrap();
    let printed_remove = UpdateRegistration {
        operation_id: Uuid::new_v4(),
        ..queued_remove
    };
    update(
        &pool,
        contest_id,
        printed_team,
        UpdateKind::Edit,
        &printed_remove,
    )
    .await
    .unwrap();
    let flag: bool =
        sqlx::query_scalar("SELECT cancel_after_delivery FROM badge_requests WHERE id=$1")
            .bind(printed_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(flag);
    let mut tx = pool.begin().await.unwrap();
    icpc_check_in_backend::replacement_badges::finish_queued_cancellation(
        &mut tx, printed_id, "Printed",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let printed_final =
        sqlx::query("SELECT status,cancel_after_delivery FROM badge_requests WHERE id=$1")
            .bind(printed_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(printed_final.get::<String, _>("status"), "Printed");
    assert!(!printed_final.get::<bool, _>("cancel_after_delivery"));

    let unlinked_contest = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id,name) VALUES ($1,'No BADGES')")
        .bind(unlinked_contest)
        .execute(&pool)
        .await
        .unwrap();
    checkin_binding(&pool, unlinked_contest).await;
    let unlinked_team = team(&pool, unlinked_contest, "008").await;
    let no_badge = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..first
    };
    assert_eq!(
        confirm(&pool, unlinked_contest, unlinked_team, &no_badge)
            .await
            .unwrap()
            .outcome,
        "accepted"
    );
    assert!(
        !snapshot(&pool, unlinked_contest)
            .await
            .unwrap()
            .unwrap()
            .automatic_badges_configured
    );
    assert_eq!(
        count(&pool, "badge_requests", "contest_id", unlinked_contest).await,
        0
    );

    let uncategorized_contest = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id,name,badge_sheet_id) VALUES ($1,'No category',$2)")
        .bind(uncategorized_contest)
        .bind(sheet_id)
        .execute(&pool)
        .await
        .unwrap();
    checkin_binding(&pool, uncategorized_contest).await;
    let uncategorized_team = team(&pool, uncategorized_contest, "010").await;
    let no_category = ConfirmRegistration {
        operation_id: Uuid::new_v4(),
        ..no_badge
    };
    assert_eq!(
        confirm(
            &pool,
            uncategorized_contest,
            uncategorized_team,
            &no_category
        )
        .await
        .unwrap()
        .outcome,
        "accepted"
    );
    assert!(
        !snapshot(&pool, uncategorized_contest)
            .await
            .unwrap()
            .unwrap()
            .automatic_badges_configured
    );
    assert_eq!(
        count(&pool, "badge_requests", "contest_id", uncategorized_contest).await,
        0
    );
}
