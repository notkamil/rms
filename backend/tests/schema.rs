use std::borrow::Cow;

use sqlx::{
    Connection, Executor, PgConnection, PgPool, Row, migrate::Migrator, postgres::PgPoolOptions,
};
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn textual_reason_migration_preserves_existing_reason_and_audit() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let mut conn = PgConnection::connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));

    let schema = format!("reason_test_{}", Uuid::new_v4().simple());
    conn.execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .unwrap();
    conn.execute(format!("SET search_path TO {schema}").as_str())
        .await
        .unwrap();
    let all = sqlx::migrate!();
    let before = Migrator {
        migrations: Cow::Owned(
            all.migrations
                .iter()
                .filter(|migration| migration.version < 20261125000007)
                .cloned()
                .collect(),
        ),
        ignore_missing: false,
        locking: false,
        no_tx: false,
    };
    before.run_direct(&mut conn).await.unwrap();

    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let registration = Uuid::new_v4();
    let installation = Uuid::new_v4();
    let operation = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Legacy test')")
        .bind(contest)
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,'007',1)",
    )
    .bind(team)
    .bind(contest)
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("INSERT INTO teams (id, contest_id, number, source_revision) VALUES (gen_random_uuid(),$1,'008',1)")
        .bind(contest).execute(&mut conn).await.unwrap();
    sqlx::query("INSERT INTO registrations (id, team_id, source_revision_at_registration, created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id, version) VALUES ($1,$2,1,'registrar',$3,'registrar',$3,9)")
        .bind(registration).bind(team).bind(installation).execute(&mut conn).await.unwrap();
    sqlx::query("INSERT INTO participant_changes (id, registration_id, slot_no, kind, original_name_snapshot, absence_reason_code, absence_reason_details) VALUES ($1,$2,1,'absent','Ada Mercer','other','Travel delay')")
        .bind(Uuid::new_v4()).bind(registration).execute(&mut conn).await.unwrap();
    let old_payload = serde_json::json!({"legacy": "kept"});
    sqlx::query("INSERT INTO client_operations (operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,$2,$3,$4,'registration.confirm','old-hash',$5,'accepted',$5)")
        .bind(operation).bind(installation).bind(contest).bind(team).bind(&old_payload)
        .execute(&mut conn).await.unwrap();
    sqlx::query("INSERT INTO registration_audit (id, registration_id, operation_id, actor_installation_id, action, after_state) VALUES ($1,$2,$3,$4,'registration.confirm',$5)")
        .bind(Uuid::new_v4()).bind(registration).bind(operation).bind(installation).bind(&old_payload)
        .execute(&mut conn).await.unwrap();

    all.run_direct(&mut conn).await.unwrap();
    let row = sqlx::query("SELECT absence_reason_code, absence_reason_details, absence_reason_text FROM participant_changes WHERE registration_id = $1")
        .bind(registration).fetch_one(&mut conn).await.unwrap();
    assert_eq!(row.get::<String, _>("absence_reason_code"), "other");
    assert_eq!(
        row.get::<String, _>("absence_reason_details"),
        "Travel delay"
    );
    assert_eq!(
        row.get::<String, _>("absence_reason_text"),
        "Other: Travel delay"
    );
    let snapshot: serde_json::Value = sqlx::query_scalar(
        "SELECT snapshot FROM registration_snapshot_v1 WHERE contest_id = $1 AND team_id = $2",
    )
    .bind(contest)
    .bind(team)
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(snapshot["id"], registration.to_string());
    assert_eq!(snapshot["slots"], serde_json::json!([]));
    let absent = &snapshot["participant_changes"][0];
    assert_eq!(absent["original_name_snapshot"], "Ada Mercer");
    assert_eq!(absent["absence_reason_code"], "other");
    assert_eq!(absent["absence_reason_details"], "Travel delay");
    assert_eq!(absent["absence_reason_text"], "Other: Travel delay");
    let events: Vec<serde_json::Value> =
        sqlx::query_scalar("SELECT to_jsonb(e) FROM team_events e WHERE contest_id = $1")
            .bind(contest)
            .fetch_all(&mut conn)
            .await
            .unwrap();
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert_eq!(event["team_id"], team.to_string());
    assert_eq!(event["kind"], "registration.initial");
    assert_eq!(event["actor_kind"], "system");
    assert_eq!(event["time_source"], "migration");
    assert!(event["operation_id"].is_null());
    assert_eq!(event["sequence"], 1);
    assert_eq!(event["format_version"], 1);
    assert_eq!(event["payload"]["operation_kind"], "migration");
    assert_eq!(event["payload"]["snapshot"]["version"], 9);
    assert_eq!(event["payload"]["snapshot"], snapshot);
    for mutation in [
        "UPDATE team_events SET sequence = 2",
        "DELETE FROM team_events",
        "TRUNCATE team_events",
    ] {
        let error = conn.execute(mutation).await.unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
    let audit: serde_json::Value =
        sqlx::query_scalar("SELECT after_state FROM registration_audit WHERE operation_id = $1")
            .bind(operation)
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(audit, old_payload);
    let request: serde_json::Value =
        sqlx::query_scalar("SELECT request_payload FROM client_operations WHERE operation_id = $1")
            .bind(operation)
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(request, old_payload);
    conn.execute(format!("DROP SCHEMA {schema} CASCADE").as_str())
        .await
        .unwrap();
}

fn assert_pg_error(error: sqlx::Error, expected_code: &str) {
    let database_error = error.as_database_error().expect("PostgreSQL error");
    assert_eq!(database_error.code().as_deref(), Some(expected_code));
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn initial_migration_preserves_data_and_enforces_identity() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        database_name.ends_with("_test"),
        "schema test requires a disposable database named *_test"
    );

    icpc_check_in_backend::migrate(&pool).await.unwrap();

    let contest_id: String = sqlx::query_scalar(
        "INSERT INTO contests (id, name) VALUES (gen_random_uuid(), 'Schema test') RETURNING id::text",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let other_contest_id: String = sqlx::query_scalar(
        "INSERT INTO contests (id, name) VALUES (gen_random_uuid(), 'Other schema test') RETURNING id::text",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let team_id: String = sqlx::query_scalar(
        "INSERT INTO teams (id, contest_id, number, source_revision) \
         VALUES (gen_random_uuid(), $1::uuid, $2, 1) RETURNING id::text",
    )
    .bind(&contest_id)
    .bind("007")
    .fetch_one(&pool)
    .await
    .unwrap();
    let actor_id: String = sqlx::query_scalar("SELECT gen_random_uuid()::text")
        .fetch_one(&pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO team_slots (team_id, slot_no, original_name) \
         VALUES ($1::uuid, 1, 'Alice Example'), ($1::uuid, 2, NULL), ($1::uuid, 3, 'Bob Example')",
    )
    .bind(&team_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO registrations \
         (id, team_id, source_revision_at_registration, created_by_kind, created_by_id, \
          last_changed_by_kind, last_changed_by_id) \
         VALUES (gen_random_uuid(), $1::uuid, 1, 'registrar', $2::uuid, \
                 'registrar', $2::uuid)",
    )
    .bind(&team_id)
    .bind(&actor_id)
    .execute(&pool)
    .await
    .unwrap();

    icpc_check_in_backend::migrate(&pool).await.unwrap();

    let number: String = sqlx::query_scalar("SELECT number FROM teams WHERE id = $1::uuid")
        .bind(&team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(number, "007");
    let slot_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM team_slots WHERE team_id = $1::uuid")
            .bind(&team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(slot_count, 3);
    let empty_slot: Option<String> = sqlx::query_scalar(
        "SELECT original_name FROM team_slots WHERE team_id = $1::uuid AND slot_no = 2",
    )
    .bind(&team_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(empty_slot, None);
    let registration_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM registrations WHERE team_id = $1::uuid")
            .bind(&team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(registration_count, 1);

    let duplicate = sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) \
         VALUES (gen_random_uuid(), $1::uuid, '007', 1)",
    )
    .bind(&contest_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_pg_error(duplicate, "23505");

    let invalid_number = sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) \
         VALUES (gen_random_uuid(), $1::uuid, '7', 1)",
    )
    .bind(&contest_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_pg_error(invalid_number, "23514");

    let invalid_slot =
        sqlx::query("INSERT INTO team_slots (team_id, slot_no) VALUES ($1::uuid, 4)")
            .bind(&team_id)
            .execute(&pool)
            .await
            .unwrap_err();
    assert_pg_error(invalid_slot, "23514");

    let duplicate_registration = sqlx::query(
        "INSERT INTO registrations \
         (id, team_id, source_revision_at_registration, created_by_kind, created_by_id, \
          last_changed_by_kind, last_changed_by_id) \
         VALUES (gen_random_uuid(), $1::uuid, 1, 'registrar', $2::uuid, \
                 'registrar', $2::uuid)",
    )
    .bind(&team_id)
    .bind(&actor_id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_pg_error(duplicate_registration, "23505");

    let same_number_elsewhere: String = sqlx::query_scalar(
        "INSERT INTO teams (id, contest_id, number, source_revision) \
         VALUES (gen_random_uuid(), $1::uuid, '007', 1) RETURNING id::text",
    )
    .bind(&other_contest_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    delete_fixture(
        &pool,
        &contest_id,
        &other_contest_id,
        &team_id,
        &same_number_elsewhere,
    )
    .await;
}

async fn delete_fixture(
    pool: &PgPool,
    contest_id: &str,
    other_contest_id: &str,
    team_id: &str,
    same_number_elsewhere: &str,
) {
    sqlx::query("DELETE FROM registrations WHERE team_id = $1::uuid")
        .bind(team_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM team_slots WHERE team_id = $1::uuid")
        .bind(team_id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM teams WHERE id IN ($1::uuid, $2::uuid)")
        .bind(team_id)
        .bind(same_number_elsewhere)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM contests WHERE id IN ($1::uuid, $2::uuid)")
        .bind(contest_id)
        .bind(other_contest_id)
        .execute(pool)
        .await
        .unwrap();
}
