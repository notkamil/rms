use std::{borrow::Cow, collections::BTreeMap};

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    admin_auth::{AdminConfig, bootstrap_admin},
    app_with_config,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";

async fn legacy_database() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL is required");
    let schema = format!("upgrade_{}", Uuid::new_v4().simple());
    let pool = PgPoolOptions::new()
        .after_connect(move |conn, _| {
            let settings = format!("SET search_path TO {schema}; SET TIME ZONE 'UTC'");
            Box::pin(async move { conn.execute(settings.as_str()).await.map(|_| ()) })
        })
        .connect(&url)
        .await
        .unwrap();
    let (name, major, schema): (String, i32, String) = sqlx::query_as(
        "SELECT current_database(), current_setting('server_version_num')::integer / 10000,
                current_setting('search_path')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(name.ends_with("_test"), "use a disposable *_test database");
    assert_eq!(
        major, 17,
        "migration verification runs against PostgreSQL 17"
    );
    pool.execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .unwrap();
    let mut legacy = sqlx::migrate!();
    legacy.migrations = Cow::Owned(
        legacy
            .iter()
            .take_while(|m| m.version < 20261211000001)
            .cloned()
            .collect(),
    );
    legacy.run(&pool).await.unwrap();
    bootstrap_admin(&pool, "legacy", "correct horse battery staple")
        .await
        .unwrap();
    pool.execute(include_str!("fixtures/pre_team_events.sql"))
        .await
        .unwrap();
    pool
}

async fn phone(app: &Router, path: &str, body: Option<&Value>, expected: StatusCode) -> Value {
    let request = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(path)
        .header("Authorization", format!("Bearer {}", "1".repeat(64)))
        .header("Content-Type", "application/json")
        .body(Body::from(body.map(Value::to_string).unwrap_or_default()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 2_000_000).await.unwrap();
    assert_eq!(
        status,
        expected,
        "{path}: {}",
        String::from_utf8_lossy(&bytes)
    );
    serde_json::from_slice(&bytes).unwrap()
}

async fn admin_cookie(app: &Router) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::post("/api/admin/login")
                .header("Origin", ORIGIN)
                .header("Content-Type", "application/json")
                .body(Body::from(
                    json!({"username":"legacy","password":"correct horse battery staple"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn legacy_api(app: &Router, contests: &[Uuid]) -> Vec<Value> {
    let mut answers = Vec::new();
    for contest in contests {
        for endpoint in ["snapshot", "changes"] {
            let path = format!("/api/contests/{contest}/{endpoint}");
            answers.push(phone(app, &path, None, StatusCode::OK).await);
        }
    }
    answers
}

// The administration dashboard can grow new counters as further migrations
// land. Compare its original fields to the pre-upgrade database independently.
async fn verify_statistics(app: &Router, cookie: &str, expected: &[Value]) {
    let response = app
        .clone()
        .oneshot(
            Request::get("/api/admin/dashboard")
                .header("Cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let dashboard: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 2_000_000).await.unwrap()).unwrap();
    let contests = dashboard["contests"].as_array().unwrap();
    assert_eq!(contests.len(), expected.len());
    for (actual, legacy) in contests.iter().zip(expected) {
        for (field, value) in legacy.as_object().unwrap() {
            assert_eq!(actual[field], *value, "dashboard {field}");
        }
    }
}

// Capture the old columns only. Later migrations can add permissions and
// configuration, but cannot change any existing key, value or association.
async fn legacy_queries(pool: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT table_name::text, format('SELECT to_jsonb(t) FROM (SELECT %s FROM %I) t ORDER BY 1',
                 string_agg(quote_ident(column_name), ', '), table_name)
         FROM information_schema.columns
         WHERE table_schema = current_schema() AND table_name <> '_sqlx_migrations'
         GROUP BY table_name ORDER BY table_name"
    ).fetch_all(pool).await.unwrap()
}

async fn read_tables(pool: &PgPool, queries: &[(String, String)]) -> BTreeMap<String, Vec<Value>> {
    let mut tables = BTreeMap::new();
    for (table, query) in queries {
        let rows = sqlx::query_scalar(query).fetch_all(pool).await.unwrap();
        tables.insert(table.clone(), rows);
    }
    tables
}

// Read actual rows, including inactive changes and false marks, before the
// event migration or its snapshot view exists. Preserve IDs instead of
// comparing the flattened (and intentionally lossy) legacy API alone.
async fn registration_rows(pool: &PgPool) -> BTreeMap<Uuid, Value> {
    let rows: Vec<(Uuid, Value)> = sqlx::query_as(
        "SELECT r.team_id, to_jsonb(r) || jsonb_build_object(
           'contest_id', t.contest_id,
           'slots', ARRAY(SELECT to_jsonb(s) FROM team_slots s
                          WHERE s.team_id = t.id ORDER BY s.slot_no),
           'participant_changes', ARRAY(SELECT to_jsonb(p) FROM participant_changes p
                          WHERE p.registration_id = r.id ORDER BY p.slot_no, p.id),
           'materials', ARRAY(SELECT to_jsonb(m) || jsonb_build_object('key', mt.key)
                          FROM registration_materials m JOIN material_types mt ON mt.id = m.material_type_id
                          WHERE m.registration_id = r.id ORDER BY m.material_type_id))
         FROM registrations r JOIN teams t ON t.id = r.team_id"
    ).fetch_all(pool).await.unwrap();
    rows.into_iter()
        .map(|(team, mut data)| {
            // PostgreSQL JSON uses +00:00 and trims trailing fractional zeros.
            for key in [
                "created_at",
                "updated_at",
                "registered_at",
                "organizer_comment_ack_at",
            ] {
                canonical_time(&mut data[key]);
            }
            for key in ["materials", "participant_changes"] {
                for item in data[key].as_array_mut().unwrap() {
                    canonical_time(&mut item["updated_at"]);
                }
            }
            (team, data)
        })
        .collect()
}

fn canonical_time(value: &mut Value) {
    if let Some(raw) = value.as_str() {
        let utc = raw.strip_suffix("+00:00").unwrap();
        let (second, fraction) = utc.split_once('.').unwrap_or((utc, ""));
        *value = json!(format!("{second}.{fraction:0<6}Z"));
    }
}

// A new search path with only the journal rules out accidentally rebuilding
// from live registrations, material definitions, slots, audit or export data.
async fn assert_replay(pool: &PgPool, expected: &BTreeMap<Uuid, Value>) {
    let queries = legacy_queries(pool).await;
    let before = read_tables(pool, &queries).await;
    let mut tx = pool.begin().await.unwrap();
    tx.execute("CREATE TEMP TABLE team_events ON COMMIT DROP AS SELECT * FROM team_events ORDER BY sequence DESC;
                SET LOCAL search_path TO pg_temp")
        .await.unwrap();
    let restored = icpc_check_in_backend::team_replay::replay(&mut tx)
        .await
        .unwrap();
    assert_eq!(restored.len(), expected.len(), "replayed teams");
    for ((contest, team), state) in restored {
        let expected = &expected[&team];
        assert_eq!(expected["contest_id"], contest.to_string());
        assert_eq!(json!(state.registration), *expected, "team {team}");
    }
    let journal: Vec<Value> =
        sqlx::query_scalar("SELECT to_jsonb(e) FROM team_events e ORDER BY 1")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(journal, before["team_events"]);
    tx.commit().await.unwrap();
    let after = read_tables(pool, &queries).await;
    for (table, rows) in before {
        assert_eq!(after[&table], rows, "replay changed {table}");
    }
}

async fn team(pool: &PgPool, contest: Uuid, number: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM teams WHERE contest_id = $1 AND number = $2")
        .bind(contest)
        .bind(number)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to an isolated PostgreSQL 17 *_test database"]
async fn upgrade_preserves_registrations_and_in_flight_work() {
    let pool = legacy_database().await;
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    let cookie = admin_cookie(&app).await;
    let contests: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM contests ORDER BY name")
        .fetch_all(&pool)
        .await
        .unwrap();
    let contest = contests[0];
    let installation: Uuid =
        sqlx::query_scalar("SELECT id FROM registrar_installations WHERE public_code='1111'")
            .fetch_one(&pool)
            .await
            .unwrap();

    let conflict_team = team(&pool, contest, "004").await;
    let conflict_path = format!("/api/contests/{contest}/teams/{conflict_team}/registrations");
    let duplicate = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
        "source_revision":2,"base_version":0,"organizer_comment_ack":true,"free_comment":"Device copy"});
    // Seed a legacy conflict before grant permissions exist. The post-upgrade
    // phone retry below goes through the authenticated route and original hash.
    let conflict = serde_json::to_value(
        icpc_check_in_backend::registration::confirm(
            &pool,
            contest,
            conflict_team,
            &serde_json::from_value(duplicate.clone()).unwrap(),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(conflict["outcome"], "conflict");
    assert_eq!(conflict["reason"], "already_registered");
    assert!(conflict["conflict_id"].is_string());

    // Prepared by an offline device, but not sent until the upgrade is complete.
    let offline_team = team(&pool, contest, "002").await;
    let offline = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
        "base_version":3,"free_comment":"Held on device"});
    let queued_team = team(&pool, contest, "001").await;
    let operation = Uuid::new_v4();
    let queued = json!({"operation_id":operation,"installation_id":installation,"team_id":queued_team,
        "kind":"registration.comment","payload":{"operation_id":operation,"installation_id":installation,
        "base_version":2,"free_comment":"Queued before migration"}});
    let operations = format!("/api/contests/{contest}/operations");
    let receipt = phone(&app, &operations, Some(&queued), StatusCode::ACCEPTED).await;
    assert_eq!(receipt["state"], "queued");

    // One acknowledgement was lost after acceptance. Keep the original
    // canonical request and digest independent of today's request DTO.
    let changed_team = team(&pool, contest, "007").await;
    let (old_id, registration_id): (Uuid, Uuid) = sqlx::query_as(
        "SELECT operation_id, r.id FROM client_operations JOIN registrations r USING (team_id)
         WHERE team_id = $1",
    )
    .bind(changed_team)
    .fetch_one(&pool)
    .await
    .unwrap();
    let old_confirm = json!({"operation_id":old_id,"installation_id":installation,"source_revision":2,
        "base_version":0,"organizer_comment_ack":false,"free_comment":"superseded"});
    let old_response = json!({"operation_id":old_id,"outcome":"accepted","registration_id":registration_id,
        "version":1,"status":"REG WITH COMM","current_source_revision":2,"reason":null});
    let canonical = json!({"contest_id":contest,"team_id":changed_team,"request":old_confirm});
    let hash = format!("{:x}", Sha256::digest(canonical.to_string().as_bytes()));
    sqlx::query("UPDATE client_operations SET request_hash=$2, request_payload=$3, response_payload=$4 WHERE operation_id=$1")
        .bind(old_id).bind(hash).bind(&old_confirm).bind(&old_response).execute(&pool).await.unwrap();

    let api = legacy_api(&app, &contests).await;
    let stats: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object(
            'id', c.id, 'total_teams', count(*), 'registered_teams', count(r.id),
            'registered_with_comment', count(*) FILTER (WHERE r.free_comment <> '' OR EXISTS
                (SELECT FROM participant_changes p WHERE p.registration_id = r.id AND p.active)),
            'inflight', count(*) FILTER (WHERE o.state = 'inflight'),
            'pending', count(*) FILTER (WHERE o.state = 'pending'),
            'undelivered', count(*) FILTER (WHERE o.desired_version > o.delivered_version),
            'unresolved_conflicts', (SELECT count(*) FROM sync_conflicts x
                WHERE x.contest_id = c.id AND x.resolved_at IS NULL))
          FROM contests c JOIN teams t ON t.contest_id = c.id
          LEFT JOIN registrations r ON r.team_id = t.id LEFT JOIN sheets_outbox o ON o.team_id = t.id
          GROUP BY c.id ORDER BY c.name, c.id"
    ).fetch_all(&pool).await.unwrap();
    let queries = legacy_queries(&pool).await;
    let before = read_tables(&pool, &queries).await;
    assert_eq!(before["registrations"].len(), 288);
    assert_eq!(before["registration_audit"].len(), 2);
    assert_eq!(before["sync_conflicts"].len(), 1);
    assert_eq!(before["operation_intake"].len(), 1);
    assert_eq!(api.len(), 4);
    let expected = registration_rows(&pool).await;
    assert_eq!(expected.len(), 288);
    assert_eq!(expected[&conflict_team]["version"], 1);
    assert_eq!(
        expected[&conflict_team]["organizer_comment_ack_at"],
        "2026-12-01T06:30:11.123456Z"
    );
    assert_eq!(
        expected[&changed_team]["participant_changes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    icpc_check_in_backend::migrate(&pool).await.unwrap();
    let after = read_tables(&pool, &queries).await;
    for (table, rows) in &before {
        assert_eq!(after[table], *rows, "legacy table {table} changed");
    }
    let upgraded = phone(&app, "/api/installations/me", None, StatusCode::OK).await;
    let grants = upgraded["contests"].as_array().unwrap();
    assert_eq!(grants.len(), 2);
    for grant in grants {
        assert_eq!(
            grant["permissions"],
            json!(["registration", "hall_admission"])
        );
    }
    let revoked = app
        .clone()
        .oneshot(
            Request::get("/api/installations/me")
                .header("Authorization", format!("Bearer {}", "2".repeat(64)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let revoked: Value =
        serde_json::from_slice(&to_bytes(revoked.into_body(), 100_000).await.unwrap()).unwrap();
    assert_eq!(revoked["contests"], json!([]));
    assert_eq!(revoked["badges"], json!([]));
    assert_eq!(legacy_api(&app, &contests).await, api);
    verify_statistics(&app, &cookie, &stats).await;
    let initial: Vec<(Uuid, String, i64, Value)> =
        sqlx::query_as("SELECT team_id, kind, sequence, payload->'snapshot' FROM team_events")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(initial.len(), expected.len());
    for (team_id, kind, sequence, data) in initial {
        assert_eq!(kind, "registration.initial");
        assert_eq!(sequence, 1);
        assert_eq!(data, expected[&team_id]);
    }

    assert_replay(&pool, &expected).await;

    // A repeated ID must return the very same conflict even though the
    // migration introduced a new source of truth for registration history.
    assert_eq!(
        phone(&app, &conflict_path, Some(&duplicate), StatusCode::CONFLICT).await,
        conflict
    );
    let id = conflict["conflict_id"].as_str().unwrap();
    let resolve = format!("/api/contests/{contest}/conflicts/{id}/resolve");
    let chosen = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
        "expected_current_version":1,"chosen_snapshot":{"version":1,"source_revision":2,
        "participant_changes":[],"free_comment":"Resolved","received_materials":["pack"]}});
    let resolved = phone(&app, &resolve, Some(&chosen), StatusCode::OK).await;
    assert_eq!(resolved["version"], 2);
    assert_eq!(
        phone(&app, &resolve, Some(&chosen), StatusCode::OK).await,
        resolved
    );

    assert_eq!(
        phone(&app, &operations, Some(&queued), StatusCode::ACCEPTED).await,
        receipt
    );
    assert!(
        icpc_check_in_backend::operation_intake::process_one(&pool)
            .await
            .unwrap()
    );
    let result = phone(
        &app,
        &format!("/api/operations/{operation}"),
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(result["state"], "accepted");
    assert_eq!(result["result"]["version"], 3);
    assert_eq!(
        phone(&app, &operations, Some(&queued), StatusCode::OK).await,
        result
    );

    let comment = format!("/api/contests/{contest}/teams/{offline_team}/registrations/comment");
    let saved = phone(&app, &comment, Some(&offline), StatusCode::OK).await;
    assert_eq!(saved["version"], 4);
    assert_eq!(
        phone(&app, &comment, Some(&offline), StatusCode::OK).await,
        saved
    );

    let new_team = team(&pool, contest, "005").await;
    let registration = format!("/api/contests/{contest}/teams/{new_team}/registrations");
    let confirm = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
        "source_revision":3,"base_version":0,"organizer_comment_ack":false,"received_materials":["pack"]});
    let registered = phone(&app, &registration, Some(&confirm), StatusCode::OK).await;
    assert_eq!(registered["status"], "REGISTRED");
    assert_eq!(registered["version"], 1);
    assert_eq!(
        phone(&app, &registration, Some(&confirm), StatusCode::OK).await,
        registered
    );
    let mut reused = confirm.clone();
    reused["free_comment"] = json!("different request");
    let rejected = phone(
        &app,
        &registration,
        Some(&reused),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(rejected["reason"], "operation_id_reused");

    let confirm_path = format!("/api/contests/{contest}/teams/{changed_team}/registrations");
    assert_eq!(
        phone(&app, &confirm_path, Some(&old_confirm), StatusCode::OK).await,
        old_response
    );
    let edit_path = format!("/api/contests/{contest}/teams/{changed_team}/registrations/edit");
    let edit = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,
        "source_revision":2,"base_version":4,"participant_changes":[{"slot_no":2,"kind":"replacement",
            "replacement_name":"Riley","replacement_surname":"Ng","replacement_reason_text":"Correction"}],
        "received_materials":["pack"]});
    let edited = phone(&app, &edit_path, Some(&edit), StatusCode::OK).await;
    assert_eq!(edited["status"], "REG WITH COMM");
    assert_eq!(edited["version"], 5);
    assert_eq!(
        phone(&app, &edit_path, Some(&edit), StatusCode::OK).await,
        edited
    );
    let badges: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, status FROM badge_requests WHERE contest_id = $1 AND number = '007' ORDER BY name"
    ).bind(contest).fetch_all(&pool).await.unwrap();
    assert_eq!(
        badges,
        [
            ("Riley".into(), "Pending".into()),
            ("Robin".into(), "Cancelled".into()),
            ("Sam".into(), "Cancelled".into())
        ]
    );

    for (team, version) in [
        (new_team, 1),
        (conflict_team, 2),
        (queued_team, 3),
        (offline_team, 4),
        (changed_team, 5),
    ] {
        let row: (String, i64, i64) = sqlx::query_as(
            "SELECT state,desired_version,delivered_version FROM sheets_outbox WHERE team_id = $1",
        )
        .bind(team)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(row, ("pending".into(), version, (version - 2).max(0)));
    }
    let event_count: i64 = sqlx::query_scalar("SELECT count(*) FROM team_events")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(event_count, 288 + 5);
    let final_rows = registration_rows(&pool).await;
    assert_eq!(
        final_rows[&queued_team]["free_comment"],
        "Queued before migration"
    );
    assert_eq!(final_rows[&offline_team]["free_comment"], "Held on device");
    assert_eq!(final_rows[&conflict_team]["free_comment"], "Resolved");
    assert_eq!(final_rows[&new_team]["id"], registered["registration_id"]);
    assert_eq!(
        final_rows[&changed_team]["id"],
        expected[&changed_team]["id"]
    );
    assert_replay(&pool, &final_rows).await;
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to an isolated PostgreSQL 17 *_test database"]
async fn replay_refuses_incomplete_or_incompatible_registration_history() {
    let pool = legacy_database().await;
    icpc_check_in_backend::migrate(&pool).await.unwrap();
    for corruption in [
        "format_version = 2",
        "kind = 'registration.unknown'",
        "team_id = gen_random_uuid()",
        "contest_id = gen_random_uuid()",
        "payload = jsonb_set(payload, '{snapshot,slots,0,team_id}', to_jsonb(gen_random_uuid()))",
        "payload = jsonb_set(payload, '{snapshot,materials,0,registration_id}', to_jsonb(gen_random_uuid()))",
        "payload = jsonb_set(payload, '{snapshot,participant_changes,0,registration_id}', to_jsonb(gen_random_uuid()))",
        "sequence = 2",
        "kind = 'registration.changed'",
        "payload = '{}'::jsonb",
    ] {
        let mut tx = pool.begin().await.unwrap();
        tx.execute(
            "CREATE TEMP TABLE team_events ON COMMIT DROP AS SELECT * FROM team_events
                    WHERE jsonb_array_length(payload->'snapshot'->'participant_changes') > 0 LIMIT 1;
                    SET LOCAL search_path TO pg_temp",
        )
        .await
        .unwrap();
        tx.execute(format!("UPDATE team_events SET {corruption}").as_str())
            .await
            .unwrap();
        assert!(
            icpc_check_in_backend::team_replay::replay(&mut tx)
                .await
                .is_err(),
            "{corruption}"
        );
        tx.rollback().await.unwrap();
    }
}
