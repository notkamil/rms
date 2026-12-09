use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use icpc_check_in_backend::{
    admin_auth::{AdminConfig, bootstrap_admin},
    app_with_config, migrate,
};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";

async fn call(
    app: &Router,
    path: &str,
    method: &str,
    body: Option<Value>,
    cookie: Option<&str>,
    bearer: Option<&str>,
) -> axum::response::Response {
    let mut request = Request::builder().uri(path).method(method);
    if let Some(cookie) = cookie {
        request = request
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, ORIGIN);
    }
    if let Some(bearer) = bearer {
        request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    if path == "/api/admin/login" {
        request = request.header(header::ORIGIN, ORIGIN);
    }
    app.clone()
        .oneshot(
            request
                .body(Body::from(
                    body.map(|value| value.to_string()).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn data(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap()
}

async fn fixture(pool: &PgPool) -> (Uuid, Uuid, Uuid) {
    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let installation = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Dashboard contest')")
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
        "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1,1,'Avery Carter')",
    )
    .bind(team)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(contest).bind(format!("TEST_{}", contest.simple())).bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .bind(json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":[]}))
        .execute(pool).await.unwrap();
    sqlx::query("INSERT INTO registrar_installations (id, display_name, secret_hash) VALUES ($1, 'Alex', $2)")
        .bind(installation).bind("0".repeat(64)).execute(pool).await.unwrap();
    (contest, team, installation)
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn dashboard_tracks_undelivered_conflicts_authors_and_safe_errors() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    migrate(&pool).await.unwrap();
    bootstrap_admin(&pool, "root", "correct horse battery staple")
        .await
        .unwrap();
    let (contest, team, installation) = fixture(&pool).await;
    let app = app_with_config(
        pool.clone(),
        Some("dev-test-token".into()),
        AdminConfig::from_origin(Some(ORIGIN.into()))
            .unwrap()
            .with_test_sheets(
                Some("TEST_CHECKIN".into()),
                Some("TEST_BADGES".into()),
                Some("/tmp/unused-credentials.json".into()),
            ),
    );
    assert_eq!(
        call(&app, "/api/admin/dashboard", "GET", None, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let login = call(
        &app,
        "/api/admin/login",
        "POST",
        Some(json!({"username":"root","password":"correct horse battery staple"})),
        None,
        None,
    )
    .await;
    let cookie = login
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let registration = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"source_revision":1,"base_version":0,"organizer_comment_ack":false,"participant_changes":[],"free_comment":"Volunteer note","received_materials":[]});
    let path = format!("/api/dev/contests/{contest}/teams/{team}/registrations");
    assert_eq!(
        call(
            &app,
            &path,
            "POST",
            Some(registration),
            None,
            Some("dev-test-token")
        )
        .await
        .status(),
        StatusCode::OK
    );
    let dashboard_response = call(
        &app,
        "/api/admin/dashboard",
        "GET",
        None,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(
        dashboard_response
            .headers()
            .get(header::CACHE_CONTROL)
            .unwrap(),
        "no-store"
    );
    let dashboard = data(dashboard_response).await;
    assert_eq!(dashboard["contests"][0]["registered_teams"], 1);
    assert_eq!(dashboard["contests"][0]["registered_with_comment"], 1);
    assert_eq!(
        dashboard["contests"][0]["checkin_spreadsheet_id"],
        format!("TEST_{}", contest.simple())
    );
    assert_eq!(dashboard["contests"][0]["checkin_sheet_gid"], 0);
    assert_eq!(dashboard["contests"][0]["undelivered"], 1);
    assert!(dashboard["integration"]["oldest_outbox_age_seconds"].is_number());
    assert!(dashboard["integration"]["sheets_pacing"]["read_requests"].is_number());
    assert!(dashboard["integration"]["sheets_pacing"]["write_requests"].is_number());
    assert!(dashboard["integration"]["sheets_pacing"]["rate_limited_requests"].is_number());
    assert!(dashboard["integration"]["sheets_pacing"]["last_successful_request_at_ms"].is_null());
    assert_eq!(dashboard["integration"]["badges_delivery_available"], false);
    assert_eq!(
        dashboard["integration"]["checkin_credentials_configured"],
        false
    );
    assert_eq!(dashboard["integration"]["badges_pending"], 0);
    assert_eq!(dashboard["integration"]["intake_queued"], 0);
    assert_eq!(
        dashboard["contests"][0]["all_backend_changes_delivered"],
        false
    );
    let actor = dashboard["audit"][0]["actor_name"].as_str().unwrap();
    assert!(actor.starts_with("Alex#") && actor.len() == 9);
    assert_eq!(dashboard["queue"][0]["team_number"], "007");
    let intake_position: i64 =
        sqlx::query_scalar("SELECT COALESCE(max(position), 0) + 1 FROM operation_intake")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO operation_intake (position,operation_id,installation_id,contest_id,team_id,kind,request_hash,request_payload) VALUES ($1,$2,$3,$4,$5,'registration.comment','test','{}'::jsonb)")
        .bind(intake_position).bind(Uuid::new_v4()).bind(installation).bind(contest).bind(team)
        .execute(&pool).await.unwrap();
    let intake_waiting = data(
        call(
            &app,
            "/api/admin/dashboard",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(intake_waiting["integration"]["intake_queued"], 1);
    assert!(intake_waiting["integration"]["intake_oldest_queued_age_seconds"].is_number());
    let badge_sheet = Uuid::new_v4();
    let category = Uuid::new_v4();
    let badge_request = Uuid::new_v4();
    let badge_outbox = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id,spreadsheet_id,sheet_gid,spreadsheet_url,column_mapping) VALUES ($1,$2,0,$3,'{}'::jsonb)")
        .bind(badge_sheet).bind(format!("TEST_{}", badge_sheet.simple())).bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_categories (id,badge_sheet_id,name,color_hex) VALUES ($1,$2,'Staff','#3DBB6B')")
        .bind(category).bind(badge_sheet).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_requests (id,badge_sheet_id,source,category_id,name,status) VALUES ($1,$2,'manual',$3,'Fictional','Pending')")
        .bind(badge_request).bind(badge_sheet).bind(category).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_outbox (id,badge_request_id,state,last_error,desired_status) VALUES ($1,$2,'blocked',$3,'Pending')")
        .bind(badge_outbox).bind(badge_request).bind("credential file /tmp/private/secret.json")
        .execute(&pool).await.unwrap();
    let badge_pending = data(
        call(
            &app,
            "/api/admin/dashboard",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        badge_pending["badge_queue"][0]["request_id"],
        badge_request.to_string()
    );
    assert_eq!(badge_pending["badge_queue"][0]["category"], "Staff");
    assert_eq!(badge_pending["integration"]["badges_blocked"], 1);
    assert_eq!(badge_pending["integration"]["badges_undelivered"], 1);
    assert!(badge_pending["integration"]["oldest_outbox_age_seconds"].is_number());
    assert!(
        !badge_pending
            .to_string()
            .contains("/tmp/private/secret.json")
    );
    sqlx::query("UPDATE badge_outbox SET state='delivered', delivered_version=desired_version, last_delivered_at=now() WHERE id=$1")
        .bind(badge_outbox).execute(&pool).await.unwrap();
    let badge_delivered = data(
        call(
            &app,
            "/api/admin/dashboard",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert!(
        badge_delivered["badge_queue"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(badge_delivered["integration"]["badges_last_successful_delivery_ms"].is_number());
    assert_eq!(badge_delivered["integration"]["badges_undelivered"], 0);
    sqlx::query("UPDATE sheets_outbox SET state = 'delivered', delivered_version = desired_version, last_delivered_at = now() WHERE team_id = $1")
        .bind(team).execute(&pool).await.unwrap();
    let delivered = data(
        call(
            &app,
            "/api/admin/dashboard",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        delivered["contests"][0]["all_backend_changes_delivered"],
        true
    );
    assert!(delivered["contests"][0]["last_successful_delivery_ms"].is_number());
    assert!(delivered["queue"].as_array().unwrap().is_empty());
    sqlx::query(
        "UPDATE sheets_outbox SET desired_version = desired_version + 1 WHERE team_id = $1",
    )
    .bind(team)
    .execute(&pool)
    .await
    .unwrap();
    let newer = data(
        call(
            &app,
            "/api/admin/dashboard",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(newer["contests"][0]["all_backend_changes_delivered"], false);
    assert_eq!(newer["queue"].as_array().unwrap().len(), 1);
    let outbox_id: Uuid = sqlx::query_scalar("SELECT id FROM sheets_outbox WHERE team_id = $1")
        .bind(team)
        .fetch_one(&pool)
        .await
        .unwrap();
    let conflict_id = Uuid::new_v4();
    sqlx::query("INSERT INTO sheets_conflicts (id, outbox_id, kind, observed_projection, desired_projection) VALUES ($1,$2,'checkin_external',$3,$4)")
        .bind(conflict_id).bind(outbox_id).bind(json!({"status":"REGISTRED"})).bind(json!({"status":"REG WITH COMM"})).execute(&pool).await.unwrap();
    sqlx::query("UPDATE sheets_outbox SET state = 'blocked', conflict_id = $2, last_error = $3 WHERE id = $1")
        .bind(outbox_id).bind(conflict_id).bind("service account file: /tmp/private/secret.json").execute(&pool).await.unwrap();
    let blocked = data(
        call(
            &app,
            "/api/admin/dashboard",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        blocked["contests"][0]["all_backend_changes_delivered"],
        false
    );
    assert_eq!(blocked["contests"][0]["blocked"], 1);
    assert_eq!(
        blocked["unresolved_conflicts"][0]["id"],
        conflict_id.to_string()
    );
    assert!(
        blocked["queue"][0]["error_summary"]
            .as_str()
            .unwrap()
            .contains("credentials")
    );
    assert!(!blocked.to_string().contains("/tmp/private/secret.json"));
    let another_contest = Uuid::new_v4();
    let admin_id: Uuid =
        sqlx::query_scalar("SELECT id FROM admin_accounts WHERE username = 'root'")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Another dashboard contest')")
        .bind(another_contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO contest_config_audit (id, contest_id, actor_id, action, before_json, after_json) VALUES ($1,$2,$3,'checkin_config',NULL,'{}'::jsonb)")
        .bind(Uuid::new_v4()).bind(another_contest).bind(admin_id).execute(&pool).await.unwrap();
    let selected = data(
        call(
            &app,
            &format!("/api/admin/dashboard?contest_id={contest}"),
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert!(
        selected["audit"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["contest_id"] == contest.to_string())
    );
    let global = data(
        call(
            &app,
            "/api/admin/dashboard?global_only=true",
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert!(!global["audit"].as_array().unwrap().is_empty());
    assert!(
        global["audit"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["contest_id"].is_null())
    );

    sqlx::query("UPDATE badge_requests SET contest_id = $1 WHERE id = $2")
        .bind(contest)
        .bind(badge_request)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, after_state) VALUES ($1,$2,'created',$3)")
        .bind(Uuid::new_v4()).bind(badge_request).bind(json!({"status":"Pending"}))
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO client_operations (operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,$2,$3,$4,'comment.update','test',$5,'rejected',$6)")
        .bind(Uuid::new_v4()).bind(installation).bind(contest).bind(team)
        .bind(json!({"free_comment":"Fictional note"})).bind(json!({"reason":"permission_denied"}))
        .execute(&pool).await.unwrap();

    for index in 0..55 {
        sqlx::query("INSERT INTO contest_config_audit (id, contest_id, actor_id, action, before_json, after_json) VALUES ($1,$2,$3,'checkin_config',$4,$5)")
            .bind(Uuid::new_v4()).bind(contest).bind(admin_id)
            .bind(json!({"value": index})).bind(json!({"value": index + 1}))
            .execute(&pool).await.unwrap();
    }
    let path = format!("/api/admin/audit?contest_id={contest}");
    assert_eq!(
        call(&app, &path, "GET", None, None, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let first_response = call(&app, &path, "GET", None, Some(&cookie), None).await;
    assert_eq!(
        first_response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let first = data(first_response).await;
    let first_events = first["events"].as_array().unwrap();
    assert_eq!(first_events.len(), 50);
    assert!(
        first_events
            .iter()
            .all(|event| event["contest_id"] == contest.to_string())
    );
    assert!(
        first_events
            .iter()
            .any(|event| event["before_state"].is_object() && event["after_state"].is_object())
    );
    let next = &first["next_cursor"];
    let second_path = format!(
        "{path}&before_ms={}&before_id={}",
        next["before_ms"].as_i64().unwrap(),
        next["before_id"].as_str().unwrap()
    );
    let second = data(call(&app, &second_path, "GET", None, Some(&cookie), None).await).await;
    let second_events = second["events"].as_array().unwrap();
    assert_eq!(second_events.len(), 8);
    assert!(second["next_cursor"].is_null());
    let first_ids: std::collections::HashSet<_> = first_events
        .iter()
        .map(|event| event["id"].as_str().unwrap())
        .collect();
    assert!(
        second_events
            .iter()
            .all(|event| !first_ids.contains(event["id"].as_str().unwrap()))
    );
    assert!(
        first_events
            .iter()
            .chain(second_events)
            .any(|event| event["source"] == "badge_request")
    );
    assert!(first_events.iter().chain(second_events).any(|event| {
        event["source"] == "operation_attempt"
            && event["details_state"]["result"]["reason"] == "permission_denied"
            && event["after_state"].is_null()
    }));
    let teams_path = format!("/api/admin/contests/{contest}/teams");
    assert_eq!(
        call(&app, &teams_path, "GET", None, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let teams_response = call(&app, &teams_path, "GET", None, Some(&cookie), None).await;
    assert_eq!(
        teams_response.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let snapshot = data(teams_response).await;
    assert_eq!(snapshot["teams"][0]["id"], team.to_string());
    assert_eq!(snapshot["teams"][0]["slots"][0], "Avery Carter");
    let team_history = data(
        call(
            &app,
            &format!("{path}&team_id={team}"),
            "GET",
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    let team_events = team_history["events"].as_array().unwrap();
    assert!(
        team_events
            .iter()
            .any(|event| event["source"] == "operation_attempt")
    );
    assert!(
        team_events
            .iter()
            .all(|event| event["source"] != "badge_request")
    );
    assert!(
        team_events
            .iter()
            .all(|event| event["source"] != "contest_config")
    );
    assert_eq!(
        call(
            &app,
            &format!("{path}&before_ms=1"),
            "GET",
            None,
            Some(&cookie),
            None
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
}
