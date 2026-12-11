use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    app_with_dev_token, migrate,
    registration_domain::ChangeKind,
    registration_snapshot::{RegistrationSnapshot, load},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

async fn post(app: &Router, route: &str, token: &str, body: &Value, status: StatusCode) -> Value {
    let response = app
        .clone()
        .oneshot(
            Request::post(route)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let actual = response.status();
    let bytes = to_bytes(response.into_body(), 100_000).await.unwrap();
    assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap()
}

async fn snapshot(pool: &PgPool, contest: Uuid, team: Uuid) -> Option<RegistrationSnapshot> {
    load(&mut pool.acquire().await.unwrap(), contest, team)
        .await
        .unwrap()
}

async fn assert_outbox(pool: &PgPool, team: Uuid, version: i64) {
    let rows: Vec<(i64, String)> =
        sqlx::query_as("SELECT desired_version, state FROM sheets_outbox WHERE team_id = $1")
            .bind(team)
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(rows, [(version, "pending".into())]);
}

async fn setup(pool: &PgPool, contest: Uuid, team: Uuid, installation: Uuid, token: &str) -> Uuid {
    let sheet = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
                 VALUES ($1,$2,0,'https://example.invalid/badges','{}')",
    )
    .bind(sheet)
    .bind(sheet.to_string())
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex)
                 VALUES (gen_random_uuid(),$1,'Contestant','#B72D20')",
    )
    .bind(sheet)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO contests (id, name, badge_sheet_id, replacement_badge_category)
                 VALUES ($1,'Round A',$2,'Contestant')",
    )
    .bind(contest)
    .bind(sheet)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision, organizer_comment)
                 VALUES ($1,$2,'007',7,'Check ID')",
    )
    .bind(team)
    .bind(contest)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO team_slots (team_id, slot_no, original_name)
                 VALUES ($1,3,NULL),($1,2,'Bob'),($1,1,'Ada')",
    )
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping)
                 VALUES ($1,$2,0,'https://example.invalid/checkin',$3)")
        .bind(contest).bind(contest.to_string()).bind(json!({
            "number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3",
            "registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":["pack"]
        })).execute(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO registrar_installations (id, display_name, secret_hash) VALUES ($1,'Sam',$2)",
    )
    .bind(installation)
    .bind(format!("{:x}", Sha256::digest(token.as_bytes())))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH a AS (INSERT INTO admin_accounts (id, username, password_hash, is_superadmin)
                VALUES (gen_random_uuid(), $3,'unused',FALSE) RETURNING id)
                INSERT INTO contest_access_grants (id, installation_id, contest_id, granted_by)
                SELECT gen_random_uuid(), $1, $2, a.id FROM a",
    )
    .bind(installation)
    .bind(contest)
    .bind(format!("admin_{}", contest.simple()))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO material_types (id, contest_id, key, display_name)
                       VALUES (gen_random_uuid(),$1,'pack','Pack') RETURNING id",
    )
    .bind(contest)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to disposable PostgreSQL"]
async fn registration_snapshot_tracks_accepted_operations_and_retains_cancelled_replacements() {
    let pool = PgPool::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    let db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(db.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let installation = Uuid::new_v4();
    let token = installation.simple().to_string().repeat(2);
    let pack = setup(&pool, contest, team, installation, &token).await;
    let app = app_with_dev_token(pool.clone(), Some("dev".into()));
    let route = format!("/api/contests/{contest}/teams/{team}/registrations");
    assert_eq!(snapshot(&pool, contest, team).await, None);

    let mut confirm = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
                             "base_version":0,"source_revision":7,"organizer_comment_ack":false});
    let rejected = post(
        &app,
        &route,
        &token,
        &confirm,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rejected["reason"], "organizer_comment_ack_required");
    assert_eq!(snapshot(&pool, contest, team).await, None);

    confirm["operation_id"] = json!(Uuid::new_v4());
    confirm["organizer_comment_ack"] = json!(true);
    confirm["occurred_at_ms"] = json!(1735787045123_i64);
    let accepted = post(&app, &route, &token, &confirm, StatusCode::OK).await;
    let first = snapshot(&pool, contest, team).await.unwrap();
    assert_eq!(
        accepted,
        json!({"operation_id":confirm["operation_id"],"outcome":"accepted",
        "registration_id":first.id,"version":1,"status":"REGISTRED","current_source_revision":7,"reason":null})
    );
    assert_eq!(
        (first.contest_id, first.team_id, first.version),
        (contest, team, 1)
    );
    assert_eq!(first.source_revision_at_registration, 7);
    assert_eq!(first.created_by_kind, "registrar");
    assert_eq!(first.created_by_id, installation);
    assert_eq!(
        first.organizer_comment_ack_hash,
        Some(format!("{:x}", Sha256::digest(b"Check ID")))
    );
    assert_eq!(
        first.organizer_comment_ack_at.as_ref(),
        Some(&first.registered_at)
    );
    assert_eq!(first.created_at, first.registered_at);
    assert_eq!(
        first
            .slots
            .iter()
            .map(|s| (s.slot_no, s.original_name.as_deref()))
            .collect::<Vec<_>>(),
        [(1, Some("Ada")), (2, Some("Bob")), (3, None)]
    );
    assert!(first.participant_changes.is_empty() && first.materials.is_empty());
    assert_outbox(&pool, team, 1).await;

    let other_contest = Uuid::new_v4();
    let other_team = Uuid::new_v4();
    sqlx::query("WITH c AS (INSERT INTO contests (id,name) VALUES ($1,'Round B') RETURNING id)
                 INSERT INTO teams (id,contest_id,number,source_revision) SELECT $2,c.id,'007',1 FROM c")
        .bind(other_contest).bind(other_team).execute(&pool).await.unwrap();
    assert_eq!(snapshot(&pool, other_contest, team).await, None);
    assert_eq!(snapshot(&pool, other_contest, other_team).await, None);
    // A writer must see its own pending registration, even on a connection
    // with a different display time zone. The other contest's 007 stays intact.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL TIME ZONE 'Asia/Kathmandu'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let other_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO registrations
                 (id, team_id, source_revision_at_registration, registered_at,
                  created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id)
                 VALUES ($1,$2,1,'2026-01-02 04:05:06.123456+03','registrar',$3,'registrar',$3)",
    )
    .bind(other_id)
    .bind(other_team)
    .bind(installation)
    .execute(&mut *tx)
    .await
    .unwrap();
    let pending = load(&mut tx, other_contest, other_team)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.id, other_id);
    assert_eq!(pending.registered_at, "2026-01-02T01:05:06.123456Z");
    assert_eq!(
        load(&mut tx, contest, team).await.unwrap().as_ref(),
        Some(&first)
    );
    tx.rollback().await.unwrap();
    assert_eq!(snapshot(&pool, other_contest, other_team).await, None);

    let late = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"base_version":1,"received_materials":["pack"]});
    let late_route = format!("/api/dev/contests/{contest}/teams/{team}/registrations/materials");
    let receipt = post(&app, &late_route, "dev", &late, StatusCode::OK).await;
    assert_eq!(receipt["status"], "REGISTRED");
    assert_eq!(receipt["version"], 2);
    let issued = snapshot(&pool, contest, team).await.unwrap();
    assert_eq!(issued.version, 2);
    assert_eq!(issued.materials.len(), 1);
    let mark = &issued.materials[0];
    assert_eq!(
        (mark.registration_id, mark.material_type_id),
        (first.id, pack)
    );
    assert_eq!(mark.key, "pack");
    assert!(mark.received);
    assert_eq!(mark.updated_by, Some(installation));
    assert_eq!(mark.updated_by_admin_id, None);
    assert_eq!(mark.updated_at, issued.updated_at);

    let note = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"base_version":2,
        "free_comment":" Follow up ","occurred_at_ms":1735787045122_i64});
    let receipt = post(
        &app,
        &format!("{route}/comment"),
        &token,
        &note,
        StatusCode::OK,
    )
    .await;
    assert_eq!(receipt["status"], "REG WITH COMM");
    assert_eq!(receipt["version"], 3);
    let commented = snapshot(&pool, contest, team).await.unwrap();
    assert_eq!(commented.version, 3);
    assert_eq!(commented.free_comment, "Follow up");
    assert_eq!(commented.materials, issued.materials);

    let edit = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"base_version":3,"source_revision":7,
        "participant_changes":[{"slot_no":1,"kind":"absent","absence_reason_text":"Ill"},
            {"slot_no":2,"kind":"replacement","replacement_name":"Grace","replacement_surname":"Hopper","replacement_reason_text":"Approved"}]});
    let edit_route = format!("{route}/edit");
    let receipt = post(&app, &edit_route, &token, &edit, StatusCode::OK).await;
    assert_eq!(receipt["status"], "REG WITH COMM");
    assert_eq!(receipt["version"], 4);
    let edited = snapshot(&pool, contest, team).await.unwrap();
    assert_eq!(edited.version, 4);
    assert_eq!(edited.id, first.id);
    assert!(!edited.materials[0].received);
    assert_eq!(edited.materials[0].updated_at, edited.updated_at);
    assert_eq!(edited.participant_changes.len(), 2);
    let absent = &edited.participant_changes[0];
    assert_eq!(
        (absent.slot_no, absent.kind, absent.active),
        (1, ChangeKind::Absent, true)
    );
    assert_eq!(absent.original_name_snapshot, "Ada");
    assert_eq!(absent.absence_reason_text.as_deref(), Some("Ill"));
    let replacement = &edited.participant_changes[1];
    assert_eq!(
        (replacement.slot_no, replacement.kind, replacement.active),
        (2, ChangeKind::Replacement, true)
    );
    assert_eq!(replacement.original_name_snapshot, "Bob");
    assert_eq!(replacement.replacement_name.as_deref(), Some("Grace"));
    assert_eq!(replacement.replacement_surname.as_deref(), Some("Hopper"));
    assert_eq!(
        replacement.replacement_reason_text.as_deref(),
        Some("Approved")
    );
    assert_eq!(
        post(&app, &edit_route, &token, &edit, StatusCode::OK).await,
        receipt
    );
    assert_eq!(snapshot(&pool, contest, team).await.as_ref(), Some(&edited));

    let mut stale = confirm.clone();
    stale["operation_id"] = json!(Uuid::new_v4());
    let conflict = post(&app, &route, &token, &stale, StatusCode::CONFLICT).await;
    assert_eq!(conflict["reason"], "already_registered");
    let conflict_id = conflict["conflict_id"].as_str().unwrap();
    assert_eq!(snapshot(&pool, contest, team).await.as_ref(), Some(&edited));
    let blocked = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"base_version":4,"free_comment":"Blocked"});
    let rejected = post(
        &app,
        &format!("{route}/comment"),
        &token,
        &blocked,
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rejected["reason"], "team_conflict_unresolved");
    assert_eq!(snapshot(&pool, contest, team).await.as_ref(), Some(&edited));
    assert_outbox(&pool, team, 4).await;

    let resolve = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"expected_current_version":4,
        "occurred_at_ms":1735787045128_i64,
        "chosen_snapshot":{"version":4,"source_revision":7,"free_comment":"","received_materials":[],"participant_changes":[]}});
    let resolved = post(
        &app,
        &format!("/api/contests/{contest}/conflicts/{conflict_id}/resolve"),
        &token,
        &resolve,
        StatusCode::OK,
    )
    .await;
    assert_eq!(resolved["status"], "REGISTRED");
    assert_eq!(resolved["version"], 5);
    let final_state = snapshot(&pool, contest, team).await.unwrap();
    assert_eq!(final_state.version, 5);
    assert_eq!(final_state.registered_at, first.registered_at);
    assert_eq!(
        final_state.organizer_comment_ack_hash,
        first.organizer_comment_ack_hash
    );
    assert_eq!(final_state.participant_changes.len(), 2);
    for (old, new) in edited
        .participant_changes
        .iter()
        .zip(&final_state.participant_changes)
    {
        assert_eq!(old.id, new.id);
        assert!(!new.active);
        assert_eq!(new.updated_at, final_state.updated_at);
    }
    let badges: Vec<(Uuid, String, i64, String)> = sqlx::query_as(
        "SELECT r.participant_change_id,r.status,o.desired_version,o.state FROM badge_requests r
         JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.contest_id = $1",
    )
    .bind(contest)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        badges,
        [(replacement.id, "Cancelled".into(), 2, "pending".into())]
    );
    assert_outbox(&pool, team, 5).await;
    let persisted: Value =
        sqlx::query_scalar("SELECT snapshot FROM registration_snapshot_v1 WHERE team_id = $1")
            .bind(team)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(serde_json::to_value(&final_state).unwrap(), persisted);

    let update = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
        "base_version":5,"received_materials":["pack"]});
    let receipt = post(
        &app,
        &format!("{route}/materials/update"),
        &token,
        &update,
        StatusCode::OK,
    )
    .await;
    assert_eq!(receipt["version"], 6);
    assert_eq!(receipt["status"], "REGISTRED");
    let updated = snapshot(&pool, contest, team).await.unwrap();
    assert_eq!(updated.version, 6);
    assert_eq!(updated.participant_changes, final_state.participant_changes);
    assert_eq!(updated.materials.len(), 1);
    assert_eq!(updated.materials[0].material_type_id, pack);
    assert!(updated.materials[0].received);
    assert_eq!(updated.materials[0].updated_by, Some(installation));
    assert_outbox(&pool, team, 6).await;
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(e) || jsonb_build_object('ms', (extract(epoch FROM occurred_at) * 1000)::bigint)
         FROM team_events e WHERE contest_id = $1 ORDER BY sequence",
    )
    .bind(contest)
    .fetch_all(&pool)
    .await
    .unwrap();
    let expected = [
        ("registration.confirm", confirm, first),
        ("materials.receive", late, issued),
        ("comment.update", note, commented),
        ("registration.edit", edit, edited),
        ("conflict.resolve", resolve, final_state),
        ("materials.update", update, updated),
    ];
    assert_eq!(events.len(), expected.len());
    for (index, (operation, command, snapshot)) in expected.into_iter().enumerate() {
        let event = &events[index];
        let kind = if index == 0 {
            "registration.confirmed"
        } else {
            "registration.changed"
        };
        assert_eq!(event["team_id"], team.to_string());
        assert_eq!(event["kind"], kind);
        assert_eq!(event["operation_id"], command["operation_id"]);
        assert_eq!(event["actor_kind"], "registrar");
        assert_eq!(event["actor_id"], installation.to_string());
        assert_eq!(event["sequence"], index + 1);
        assert_eq!(event["format_version"], 1);
        if let Some(ms) = command.get("occurred_at_ms") {
            assert_eq!(event["time_source"], "device");
            assert_eq!(event["ms"], *ms);
        } else {
            assert_eq!(event["time_source"], "server");
            assert_eq!(event["occurred_at"], event["received_at"]);
        }
        assert_eq!(event["payload"]["operation_kind"], operation);
        assert_eq!(event["payload"]["snapshot"], json!(snapshot));
    }
}
