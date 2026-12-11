use std::borrow::Cow;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    admin_auth::{self, AdminConfig},
    app_with_config, change_feed, migrate,
};
use serde_json::{Value, json};
use sqlx::{Executor, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";

async fn request(
    app: &Router,
    path: &str,
    auth: &str,
    data: Option<&Value>,
    status: StatusCode,
) -> Value {
    let mut request = Request::builder()
        .uri(path)
        .method(if data.is_some() { "POST" } else { "GET" })
        .header("Content-Type", "application/json");
    if auth.starts_with("Bearer ") {
        request = request.header("Authorization", auth);
    } else {
        request = request.header("Cookie", auth);
    }
    let response = app
        .clone()
        .oneshot(
            request
                .body(Body::from(data.map(Value::to_string).unwrap_or_default()))
                .unwrap(),
        )
        .await
        .unwrap();
    let actual = response.status();
    let body = to_bytes(response.into_body(), 4_000_000).await.unwrap();
    assert_eq!(actual, status, "{path} {}", String::from_utf8_lossy(&body));
    if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL database"]
async fn team_history_is_scoped_ordered_and_deduplicates_the_registration_audit() {
    let pool = PgPool::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    let name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(name.ends_with("_test"));
    let mut before = sqlx::migrate!();
    before.migrations = Cow::Owned(
        before
            .iter()
            .take_while(|m| m.version < 20261211000001)
            .cloned()
            .collect(),
    );
    before.run(&pool).await.unwrap();
    admin_auth::bootstrap_admin(&pool, "legacy", "correct horse battery staple")
        .await
        .unwrap();
    pool.execute(include_str!("fixtures/pre_team_events.sql"))
        .await
        .unwrap();
    migrate(&pool).await.unwrap();
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    let login = app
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
    let cookie = login.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let (contest, team, new, device): (Uuid, Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT t.contest_id, t.id, n.id, i.id FROM teams t JOIN teams n USING (contest_id)
         CROSS JOIN registrar_installations i WHERE t.number='007' AND n.number='005' AND i.public_code='1111' LIMIT 1"
    ).fetch_one(&pool).await.unwrap();
    let other: Uuid = sqlx::query_scalar("SELECT id FROM contests WHERE id <> $1")
        .bind(contest)
        .fetch_one(&pool)
        .await
        .unwrap();
    let token = format!("Bearer {}", "1".repeat(64));
    let phone = format!("/api/contests/{contest}/team-states");
    let admin = format!("/api/admin/contests/{contest}/teams/{team}/state");
    request(&app, &phone, "", None, StatusCode::UNAUTHORIZED).await;
    request(
        &app,
        &phone,
        &format!("Bearer {}", "2".repeat(64)),
        None,
        StatusCode::FORBIDDEN,
    )
    .await;
    request(&app, &admin, "", None, StatusCode::UNAUTHORIZED).await;
    request(
        &app,
        &admin.replace(&contest.to_string(), &other.to_string()),
        cookie,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    let migrated = request(&app, &admin, cookie, None, StatusCode::OK).await;
    assert_eq!(migrated["hall_admission_enabled"], false);
    assert_eq!(migrated["registration_version"], 4);
    assert_eq!(migrated["last_sequence"], 1);
    let history = migrated["history"].as_array().unwrap();
    assert_eq!(history.len(), 4);
    assert_eq!(
        history
            .iter()
            .filter(|e| e["kind"] == "badge.created" && e["source"] == "service")
            .count(),
        2
    );
    assert_eq!(history[0]["source"], "legacy");
    assert_eq!(history[0]["after_state"]["version"], 1);
    assert_eq!(history[1]["kind"], "registration.initial");
    assert_eq!(history[1]["time_source"], "migration");
    assert_eq!(history[1]["actor_kind"], "system");
    assert_eq!(migrated["latest_admission"], Value::Null);
    assert_eq!(migrated["active_disqualification"], Value::Null);

    for value in [false, true] {
        if value {
            sqlx::query("UPDATE contests SET hall_admission_enabled = TRUE WHERE id = $1")
                .bind(contest)
                .execute(&pool)
                .await
                .unwrap();
        }
        let head = app
            .clone()
            .oneshot(
                Request::head(&phone)
                    .header("Authorization", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(head.status(), StatusCode::OK);
        assert_eq!(
            head.headers()["x-hall-admission-enabled"],
            value.to_string()
        );
    }
    let path = format!("/api/contests/{contest}/teams/{new}/registrations");
    let confirm = json!({"operation_id":Uuid::new_v4(),"installation_id":device,"base_version":0,
        "source_revision":3,"organizer_comment_ack": false, "received_materials":["pack"]});
    request(&app, &path, &token, Some(&confirm), StatusCode::OK).await;
    let edit = json!({"operation_id":Uuid::new_v4(),"installation_id":device,"base_version":1,
        "free_comment":"Delayed edit", "occurred_at_ms":1234567});
    for _ in 0..2 {
        request(
            &app,
            &format!("{path}/comment"),
            &token,
            Some(&edit),
            StatusCode::OK,
        )
        .await;
    }
    let stale = json!({"operation_id":Uuid::new_v4(),"installation_id":device,"base_version":1,
        "free_comment":"Conflict"});
    request(
        &app,
        &format!("{path}/comment"),
        &token,
        Some(&stale),
        StatusCode::CONFLICT,
    )
    .await;
    let rejected = json!({"operation_id":Uuid::new_v4(),"installation_id":device,"base_version":2,
        "received_materials":["not-a-material"]});
    request(
        &app,
        &format!("{path}/materials/update"),
        &token,
        Some(&rejected),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    let mut tx = pool.begin().await.unwrap();
    change_feed::append_sheet(&mut tx, contest, new, 2, "delivered")
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let states = request(&app, &phone, &token, None, StatusCode::OK).await;
    assert_eq!(
        states,
        request(&app, &phone, &token, None, StatusCode::OK).await
    );
    assert_eq!(states["contest_id"], contest.to_string());
    let teams = states["teams"].as_array().unwrap();
    assert_eq!(teams.len(), 180);
    let initial = teams
        .iter()
        .find(|t| t["team_id"] == team.to_string())
        .unwrap();
    assert_eq!(initial["registration_version"], 4);
    assert_eq!(initial["history"].as_array().unwrap().len(), 4);
    assert!(!states.to_string().contains("superseded"));
    assert!(!states.to_string().contains("Delayed edit"));
    let current = teams
        .iter()
        .find(|t| t["team_id"] == new.to_string())
        .unwrap();
    assert_eq!(current["last_sequence"], 2);
    assert_eq!(current["registration_version"], 2);
    let h = current["history"].as_array().unwrap();
    assert_eq!(h.len(), 5);
    assert!(h.iter().any(|e| e["outcome"] == "rejected"));
    assert_eq!(h[0]["kind"], "registration.confirmed");
    assert_eq!(h[0]["time_source"], "server");
    assert_eq!(h[0]["occurred_at_ms"], h[0]["received_at_ms"]);
    assert_eq!(h[1]["kind"], "registration.changed");
    assert_eq!(h[1]["operation_kind"], "comment.update");
    assert_eq!(h[1]["actor_name"], "Registrar 1111#1111");
    assert_eq!(h[1]["time_source"], "device");
    assert_eq!(h[1]["occurred_at_ms"], 1234567);
    assert!(h[1]["received_at_ms"].as_i64().unwrap() > 1234567);
    assert!(h.iter().any(|e| e["outcome"] == "conflict"));
    assert!(
        h.iter()
            .any(|e| e["kind"] == "sheets.delivery" && e["outcome"] == "delivered")
    );

    // A newly approved hall-only phone has no local outbox or private receipt
    // for the registrar's operation. It must discover the conflict from history.
    let hall: Uuid = sqlx::query_scalar(
        "UPDATE contest_access_grants SET permissions=ARRAY['hall_admission'], revoked_at=NULL, revoked_by=NULL
         WHERE contest_id=$1 AND installation_id=(SELECT id FROM registrar_installations WHERE public_code='2222')
         RETURNING installation_id",
    )
    .bind(contest)
    .fetch_one(&pool)
    .await
    .unwrap();
    let hall_token = format!("Bearer {}", "2".repeat(64));
    let fresh = request(&app, &phone, &hall_token, None, StatusCode::OK).await;
    let history = fresh["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["team_id"] == new.to_string())
        .unwrap()["history"]
        .as_array()
        .unwrap();
    let entry = history
        .iter()
        .find(|e| e["id"] == stale["operation_id"])
        .unwrap();
    let id = entry["conflict_id"]
        .as_str()
        .expect("discoverable conflict");
    assert_eq!(entry["outcome"], "conflict");
    assert_eq!(
        history
            .iter()
            .filter(|e| e.get("conflict_id").is_some())
            .count(),
        1
    );
    for field in [
        "request_payload",
        "before_state",
        "after_state",
        "proposed_snapshot",
    ] {
        assert!(entry.get(field).is_none());
    }
    let path = format!("/api/contests/{contest}/conflicts/{id}");
    let detail = request(&app, &path, &hall_token, None, StatusCode::OK).await;
    assert_eq!(detail["operation_id"], stale["operation_id"]);
    assert_eq!(detail["team_id"], new.to_string());
    assert_eq!(detail["author"]["id"], device.to_string());
    assert_eq!(detail["base_snapshot"]["version"], 1);
    assert_eq!(detail["current_snapshot"]["free_comment"], "Delayed edit");
    assert_eq!(detail["proposed_snapshot"]["free_comment"], "Conflict");
    request(
        &app,
        &format!("/api/contests/{other}/conflicts/{id}"),
        &hall_token,
        None,
        StatusCode::NOT_FOUND,
    )
    .await;
    let denied = request(
        &app,
        &format!("{path}/resolve"),
        &hall_token,
        Some(
            &json!({"operation_id":Uuid::new_v4(), "installation_id":hall,
            "expected_current_version":2, "chosen_snapshot":detail["current_snapshot"]}),
        ),
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(denied["reason"], "permission_denied");
    assert_eq!(
        request(&app, &path, &hall_token, None, StatusCode::OK).await,
        detail
    );
}
