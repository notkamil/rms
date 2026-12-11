use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use icpc_check_in_backend::{
    admin_auth::bootstrap_admin,
    change_feed, migrate, operation_intake,
    registration_update::{self, UpdateKind, UpdateRegistration},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture(pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid) {
    let admin = bootstrap_admin(pool, "intake-root", "correct horse battery staple")
        .await
        .unwrap();
    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let installation = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Intake test')")
        .bind(contest)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,'007',1)",
    )
    .bind(team)
    .bind(contest)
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
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(contest).bind(format!("TEST_{}", contest.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .bind(json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":[]}))
        .execute(pool).await.unwrap();
    let secret = "fe189463a78d038ac14463e6b9384d21058ea74e17601b0ab0138f0cfad67018";
    let hash = format!("{:x}", Sha256::digest(secret.as_bytes()));
    sqlx::query("INSERT INTO registrar_installations (id, display_name, secret_hash, public_code) VALUES ($1,'Intake registrar',$2,'9431')")
        .bind(installation).bind(hash).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO contest_access_grants (id, installation_id, contest_id, granted_by) VALUES ($1,$2,$3,$4)")
        .bind(Uuid::new_v4()).bind(installation).bind(contest).bind(admin).execute(pool).await.unwrap();
    (contest, team, installation, admin)
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn queued_receipt_is_durable_idempotent_and_separate_from_business_result() {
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
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let (contest, team, installation, _admin) = fixture(&pool).await;
    let operation = Uuid::new_v4();
    let registration = operation_intake::IntakeRequest {
        operation_id: operation,
        installation_id: installation,
        team_id: team,
        kind: "registration.confirm".into(),
        payload: json!({"operation_id":operation,"installation_id":installation,"source_revision":1,
            "base_version":0,"organizer_comment_ack":true,"participant_changes":[],"free_comment":"",
            "received_materials":[],"occurred_at_ms":1735787045123_i64}),
    };
    for invalid in [json!(-1), json!(i64::MAX), json!("yesterday")] {
        let mut bad = registration.clone();
        bad.payload["occurred_at_ms"] = invalid;
        assert!(matches!(
            operation_intake::enqueue(&pool, contest, &bad).await,
            Err(operation_intake::IntakeError::Invalid)
        ));
    }
    let receipt = operation_intake::enqueue(&pool, contest, &registration)
        .await
        .unwrap();
    assert_eq!(receipt.state, "queued");
    assert!(receipt.result.is_none());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM registrations WHERE team_id = $1")
        .bind(team)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(
        operation_intake::enqueue(&pool, contest, &registration)
            .await
            .unwrap()
            .state,
        "queued"
    );
    let queue_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM operation_intake WHERE operation_id = $1")
            .bind(operation)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(queue_count, 1);
    let mut altered = registration.clone();
    altered.payload["free_comment"] = json!("different");
    assert!(matches!(
        operation_intake::enqueue(&pool, contest, &altered).await,
        Err(operation_intake::IntakeError::Reused)
    ));

    // Simulate a storage failure during receipt finalization. None of the
    // business transaction may escape, and retrying must still work.
    sqlx::query("ALTER TABLE operation_intake ADD CONSTRAINT fail_accept CHECK (state <> 'accepted') NOT VALID")
        .execute(&pool).await.unwrap();
    assert!(operation_intake::process_one(&pool).await.is_err());
    let escaped: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM client_operations WHERE operation_id = $1)
             OR EXISTS (SELECT FROM registrations WHERE team_id = $2)
             OR EXISTS (SELECT FROM team_events WHERE team_id = $2)
             OR EXISTS (SELECT FROM registration_audit WHERE operation_id = $1)
             OR EXISTS (SELECT FROM sheets_outbox WHERE team_id = $2)
             OR EXISTS (SELECT FROM change_events WHERE operation_id = $1)",
    )
    .bind(operation)
    .bind(team)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        !escaped,
        "registration partially committed without its queue receipt"
    );
    sqlx::query("ALTER TABLE operation_intake DROP CONSTRAINT fail_accept")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE operation_intake SET next_attempt_at = now() WHERE operation_id = $1")
        .bind(operation)
        .execute(&pool)
        .await
        .unwrap();
    assert!(operation_intake::process_one(&pool).await.unwrap());
    let processed = operation_intake::status(&pool, installation, operation)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(processed.state, "accepted");
    assert_eq!(processed.result.unwrap().version, Some(1));
    let recorded: (String, i64, bool) = sqlx::query_as(
        "SELECT e.time_source, (extract(epoch FROM e.occurred_at) * 1000)::bigint,
                e.received_at = q.created_at
         FROM team_events e JOIN operation_intake q USING (operation_id)
         WHERE e.operation_id = $1",
    )
    .bind(operation)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(recorded, ("device".into(), 1735787045123, true));
    assert!(
        operation_intake::status(&pool, Uuid::new_v4(), operation)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        operation_intake::enqueue(&pool, contest, &registration)
            .await
            .unwrap()
            .state,
        "accepted"
    );
    assert_eq!(
        change_feed::page(&pool, contest, 0, 10)
            .await
            .unwrap()
            .events
            .len(),
        1
    );

    let comment_id = Uuid::new_v4();
    let comment = operation_intake::IntakeRequest {
        operation_id: comment_id,
        installation_id: installation,
        team_id: team,
        kind: "registration.comment".into(),
        payload: json!({"operation_id":comment_id,"installation_id":installation,"base_version":1,
            "free_comment":"After crash","participant_changes":[],"received_materials":[],
            "occurred_at_ms":1735787045124_i64}),
    };
    assert_eq!(
        operation_intake::enqueue(&pool, contest, &comment)
            .await
            .unwrap()
            .state,
        "queued"
    );
    let direct: UpdateRegistration = serde_json::from_value(comment.payload.clone()).unwrap();
    assert_eq!(
        registration_update::update_with_access(
            &pool,
            contest,
            team,
            UpdateKind::EditComment,
            &direct,
            true
        )
        .await
        .unwrap()
        .outcome,
        "accepted"
    );
    assert_eq!(
        operation_intake::status(&pool, installation, comment_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "queued"
    );
    assert!(operation_intake::process_one(&pool).await.unwrap());
    assert_eq!(
        operation_intake::status(&pool, installation, comment_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "accepted"
    );
    let audit_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM registration_audit WHERE operation_id = $1")
            .bind(comment_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(audit_count, 1);
    let fallback: (String, bool) = sqlx::query_as(
        "SELECT e.time_source, e.occurred_at = c.created_at AND e.received_at = c.created_at
         FROM team_events e JOIN client_operations c USING (operation_id)
         WHERE e.operation_id = $1",
    )
    .bind(comment_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(fallback, ("server".into(), true));

    // Before timestamp support, extras were included in the raw intake hash.
    // Even an unparseable extra must not strand an existing receipt.
    let mut legacy = comment.clone();
    legacy.operation_id = Uuid::new_v4();
    legacy.payload["operation_id"] = json!(legacy.operation_id);
    legacy.payload["occurred_at_ms"] = json!("unknown");
    let hash = format!(
        "{:x}",
        Sha256::digest(
            json!({"contest_id":contest,"request":legacy})
                .to_string()
                .as_bytes()
        )
    );
    sqlx::query("WITH tick AS (UPDATE operation_intake_clock SET position=position+1 RETURNING position)
        INSERT INTO operation_intake (position, operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, state)
        SELECT position,$1,$2,$3,$4,$5,$6,$7,'rejected' FROM tick")
        .bind(legacy.operation_id).bind(installation).bind(contest).bind(team).bind(&legacy.kind)
        .bind(hash).bind(&legacy.payload).execute(&pool).await.unwrap();
    assert_eq!(
        operation_intake::enqueue(&pool, contest, &legacy)
            .await
            .unwrap()
            .state,
        "rejected"
    );
    assert_eq!(
        change_feed::page(&pool, contest, 0, 10)
            .await
            .unwrap()
            .events
            .len(),
        2
    );

    let other_team = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,'008',1)",
    )
    .bind(other_team)
    .bind(contest)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1,1,'Eli Brooks')",
    )
    .bind(other_team)
    .execute(&pool)
    .await
    .unwrap();
    let stale_id = Uuid::new_v4();
    let stale = operation_intake::IntakeRequest {
        operation_id: stale_id,
        installation_id: installation,
        team_id: team,
        kind: "registration.comment".into(),
        payload: json!({"operation_id":stale_id,"installation_id":installation,
            "base_version":0,"free_comment":"Must conflict"}),
    };
    let next_id = Uuid::new_v4();
    let next = operation_intake::IntakeRequest {
        operation_id: next_id,
        installation_id: installation,
        team_id: other_team,
        kind: "registration.confirm".into(),
        payload: json!({"operation_id":next_id,"installation_id":installation,
            "source_revision":1,"base_version":0,"organizer_comment_ack":true,
            "participant_changes":[],"free_comment":"","received_materials":[]}),
    };
    operation_intake::enqueue_batch(&pool, contest, &[stale, next])
        .await
        .unwrap();
    let (worker_a, worker_b) = tokio::join!(
        operation_intake::process_one(&pool),
        operation_intake::process_one(&pool)
    );
    worker_a.unwrap();
    worker_b.unwrap();
    while operation_intake::process_one(&pool).await.unwrap() {}
    assert_eq!(
        operation_intake::status(&pool, installation, stale_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "conflict"
    );
    assert_eq!(
        operation_intake::status(&pool, installation, next_id)
            .await
            .unwrap()
            .unwrap()
            .state,
        "accepted"
    );
    let other_registrations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM registrations WHERE team_id = $1")
            .bind(other_team)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(other_registrations, 1);

    let bootstrap_path = format!("/api/contests/{contest}/bootstrap");
    let expected_cursor = change_feed::position(&pool).await.unwrap();
    let bearer = "Bearer fe189463a78d038ac14463e6b9384d21058ea74e17601b0ab0138f0cfad67018";
    let bootstrap = icpc_check_in_backend::app(pool.clone())
        .oneshot(
            Request::builder()
                .uri(&bootstrap_path)
                .header(header::AUTHORIZATION, bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bootstrap.status(), StatusCode::OK);
    let bootstrap_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(bootstrap.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(bootstrap_json["cursor"], expected_cursor);
    assert_eq!(bootstrap_json["snapshot"]["id"], contest.to_string());
    let unauthenticated_bootstrap = icpc_check_in_backend::app(pool.clone())
        .oneshot(
            Request::builder()
                .uri(&bootstrap_path)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthenticated_bootstrap.status(), StatusCode::UNAUTHORIZED);

    let denied_id = Uuid::new_v4();
    let denied = operation_intake::IntakeRequest {
        operation_id: denied_id,
        installation_id: installation,
        team_id: other_team,
        kind: "registration.comment".into(),
        payload: json!({"operation_id":denied_id,"installation_id":installation,"base_version":1,
            "free_comment":"Denied change","participant_changes":[],"received_materials":[]}),
    };
    operation_intake::enqueue(&pool, contest, &denied)
        .await
        .unwrap();
    sqlx::query("UPDATE contest_access_grants SET revoked_at = now() WHERE installation_id = $1 AND contest_id = $2")
        .bind(installation).bind(contest).execute(&pool).await.unwrap();
    let forbidden_bootstrap = icpc_check_in_backend::app(pool.clone())
        .oneshot(
            Request::builder()
                .uri(&bootstrap_path)
                .header(header::AUTHORIZATION, bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden_bootstrap.status(), StatusCode::FORBIDDEN);
    assert!(operation_intake::process_one(&pool).await.unwrap());
    let status = operation_intake::status(&pool, installation, denied_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.state, "rejected");
    assert_eq!(
        status.result.unwrap().reason.as_deref(),
        Some("permission_denied")
    );
    let comment: String = sqlx::query("SELECT free_comment FROM registrations WHERE team_id = $1")
        .bind(team)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("free_comment");
    assert_eq!(comment, "After crash");

    let app = icpc_check_in_backend::app(pool.clone());
    let status_path = format!("/api/operations/{operation}");
    let unauthenticated = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&status_path)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
    let own_status = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&status_path)
                .header(header::AUTHORIZATION, bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(own_status.status(), StatusCode::OK);
    let unseen = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/operations/{}", Uuid::new_v4()))
                .header(header::AUTHORIZATION, bearer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unseen.status(), StatusCode::NOT_FOUND);
    let queued_again = operation_intake::IntakeRequest {
        operation_id: Uuid::new_v4(),
        installation_id: installation,
        team_id: team,
        kind: "registration.comment".into(),
        payload: json!({"operation_id":Uuid::nil(),"installation_id":installation,"base_version":2,
            "free_comment":"Queued via HTTP"}),
    };
    let mut queued_again = queued_again;
    queued_again.payload["operation_id"] = json!(queued_again.operation_id);
    let endpoint = format!("/api/contests/{contest}/operations");
    let forbidden = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&endpoint)
                .header(header::AUTHORIZATION, bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&operation_intake::IntakeRequest {
                        installation_id: Uuid::new_v4(),
                        ..queued_again.clone()
                    })
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let queued_response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&endpoint)
                .header(header::AUTHORIZATION, bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&queued_again).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(queued_response.status(), StatusCode::ACCEPTED);

    let racing_id = Uuid::new_v4();
    let racing = operation_intake::IntakeRequest {
        operation_id: racing_id,
        installation_id: installation,
        team_id: team,
        kind: "registration.comment".into(),
        payload: json!({"operation_id":racing_id,"installation_id":installation,"base_version":2,
            "free_comment":"Concurrent retry"}),
    };
    let (first, second) = tokio::join!(
        operation_intake::enqueue(&pool, contest, &racing),
        operation_intake::enqueue(&pool, contest, &racing),
    );
    assert_eq!(first.unwrap().state, "queued");
    assert_eq!(second.unwrap().state, "queued");
    let racing_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM operation_intake WHERE operation_id = $1")
            .bind(racing_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(racing_rows, 1);

    let mut batch_first = queued_again.clone();
    batch_first.operation_id = Uuid::new_v4();
    batch_first.payload["operation_id"] = json!(batch_first.operation_id);
    let mut batch_last = batch_first.clone();
    batch_last.operation_id = Uuid::new_v4();
    batch_last.payload["operation_id"] = json!(batch_last.operation_id);
    batch_last.payload["free_comment"] = json!("Last in batch");
    let mut reused = queued_again.clone();
    reused.payload["free_comment"] = json!("Changed payload for same ID");
    let mut invalid = batch_first.clone();
    invalid.operation_id = Uuid::new_v4();
    invalid.payload["operation_id"] = json!(invalid.operation_id);
    invalid.payload["base_version"] = json!("not a number");
    let batch_body =
        json!({"operations": [queued_again, batch_first, invalid, reused, batch_last]});
    let batch_path = format!("/api/contests/{contest}/operations/batch");
    let before_batch: i64 = sqlx::query_scalar("SELECT count(*) FROM operation_intake")
        .fetch_one(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(&batch_path)
                    .header(header::AUTHORIZATION, bearer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(batch_body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let receipt: operation_intake::IntakeBatchReceipt = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(receipt.results.len(), 5);
        assert_eq!(
            receipt
                .results
                .iter()
                .map(|item| item.state.as_str())
                .collect::<Vec<_>>(),
            vec!["queued", "queued", "rejected", "rejected", "queued"]
        );
        assert_eq!(
            receipt.results[2].reason.as_deref(),
            Some("invalid_operation")
        );
        assert_eq!(
            receipt.results[3].reason.as_deref(),
            Some("operation_id_reused")
        );
    }
    let after_batch: i64 = sqlx::query_scalar("SELECT count(*) FROM operation_intake")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(after_batch - before_batch, 2);
    let foreign_batch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&batch_path)
                .header(header::AUTHORIZATION, bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"operations": [{"operation_id":Uuid::new_v4(),
            "installation_id":Uuid::new_v4(),"team_id":team,"kind":"registration.comment",
            "payload":{}}]})
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(foreign_batch.status(), StatusCode::FORBIDDEN);
    let oversized = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&batch_path)
                .header(header::AUTHORIZATION, bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"operations": vec![batch_first.clone(); 11]}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(oversized.status(), StatusCode::BAD_REQUEST);

    let mut overload = racing.clone();
    let queued_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM operation_intake WHERE state = 'queued' AND installation_id = $1",
    )
    .bind(installation)
    .fetch_one(&pool)
    .await
    .unwrap();
    for _ in queued_count..500 {
        overload.operation_id = Uuid::new_v4();
        overload.payload["operation_id"] = json!(overload.operation_id);
        assert_eq!(
            operation_intake::enqueue(&pool, contest, &overload)
                .await
                .unwrap()
                .state,
            "queued"
        );
    }
    overload.operation_id = Uuid::new_v4();
    overload.payload["operation_id"] = json!(overload.operation_id);
    let overloaded_batch = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(&batch_path)
                .header(header::AUTHORIZATION, bearer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"operations": [batch_first, overload]}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overloaded_batch.status(), StatusCode::OK);
    let overloaded_receipt: operation_intake::IntakeBatchReceipt = serde_json::from_slice(
        &axum::body::to_bytes(overloaded_batch.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(overloaded_receipt.results[0].state, "queued");
    assert_eq!(overloaded_receipt.results[1].state, "retry");
    assert_eq!(
        overloaded_receipt.results[1].reason.as_deref(),
        Some("overloaded")
    );
    overload.operation_id = Uuid::new_v4();
    overload.payload["operation_id"] = json!(overload.operation_id);
    assert!(matches!(
        operation_intake::enqueue(&pool, contest, &overload).await,
        Err(operation_intake::IntakeError::Overloaded)
    ));
}
