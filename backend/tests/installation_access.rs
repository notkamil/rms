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
use sqlx::{Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";
const SECRET: &str = "fe189463a78d038ac14463e6b9384d21058ea74e17601b0ab0138f0cfad67018";
const PRINTER_SECRET: &str = "8b1b12e7fbe21a5ef6e47c9e32b8cd358a705e7690cbe34936fa1c2ac9697021";

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    bearer: Option<&str>,
    cookie: Option<&str>,
    csrf: Option<&str>,
) -> axum::response::Response {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(value) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {value}"));
    }
    if let Some(value) = cookie {
        builder = builder.header(header::COOKIE, value);
    }
    if let Some(value) = csrf {
        builder = builder.header("X-CSRF-Token", value);
    }
    if cookie.is_some() || path == "/api/admin/login" {
        builder = builder.header(header::ORIGIN, ORIGIN);
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    app.clone()
        .oneshot(
            builder
                .body(Body::from(
                    body.map(|value| value.to_string()).unwrap_or_default(),
                ))
                .unwrap(),
        )
        .await
        .unwrap()
}

async fn json_body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap()
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn onboarding_approval_revocation_and_terminal_denial() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    bootstrap_admin(&pool, "root", "correct horse battery staple")
        .await
        .unwrap();

    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let installation = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Test contest')")
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,'007',1)",
    )
    .bind(team)
    .bind(contest)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1,1,'Ada Mercer')",
    )
    .bind(team)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(contest).bind(format!("TEST_{}", contest.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
        .bind(json!({"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT","material_columns":[]}))
        .execute(&pool).await.unwrap();
    let badge_sheet = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4)")
        .bind(badge_sheet).bind(format!("TEST_{}", badge_sheet.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_BADGES/edit?gid=0")
        .bind(json!({})).execute(&pool).await.unwrap();
    sqlx::query("UPDATE contests SET badge_sheet_id = $2 WHERE id = $1")
        .bind(contest)
        .bind(badge_sheet)
        .execute(&pool)
        .await
        .unwrap();

    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    let hello = call(
        &app,
        "GET",
        "/api/installations/hello",
        None,
        None,
        None,
        None,
    )
    .await;
    assert_eq!(hello.status(), StatusCode::OK);
    assert_eq!(json_body(hello).await["service"], "icpc-check-in");
    let create = json!({"installation_id":installation,"display_name":"Alex","secret":SECRET});
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/installations",
            Some(create.clone()),
            None,
            None,
            None
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/installations",
            Some(create),
            None,
            None,
            None
        )
        .await
        .status(),
        StatusCode::OK
    );

    let login = call(
        &app,
        "POST",
        "/api/admin/login",
        Some(json!({"username":"root","password":"correct horse battery staple"})),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(login.status(), StatusCode::OK);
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
    let csrf = json_body(login).await["csrf_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/access/code",
            Some(json!({"kind":"contest","resource_id":contest,"code":"fictional-contest-code"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let pending = call(
        &app,
        "POST",
        "/api/installations/contest-requests",
        Some(json!({"code":"fictional-contest-code"})),
        Some(SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(pending.status(), StatusCode::CREATED);
    let request_id =
        Uuid::parse_str(json_body(pending).await["request_id"].as_str().unwrap()).unwrap();
    let snapshot_path = format!("/api/contests/{contest}/snapshot");
    let changes_path = format!("/api/contests/{contest}/changes?after=0&limit=10");
    assert_eq!(
        call(&app, "GET", &snapshot_path, None, Some(SECRET), None, None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "GET", &snapshot_path, None, None, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", &changes_path, None, Some(SECRET), None, None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let status = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert!(status["contests"].as_array().unwrap().is_empty());
    let first_public_code = status["public_code"].as_str().unwrap();
    assert_eq!(first_public_code.len(), 4);
    assert!(first_public_code.chars().all(|c| c.is_ascii_digit()));
    assert_eq!(status["contest_requests"][0]["state"], "pending");

    let decision_path = format!("/api/admin/access/requests/{request_id}/decision");
    assert_eq!(
        call(
            &app,
            "POST",
            &decision_path,
            Some(json!({"kind":"contest","decision":"approved"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, "GET", &snapshot_path, None, Some(SECRET), None, None)
            .await
            .status(),
        StatusCode::OK
    );
    let changes = call(&app, "GET", &changes_path, None, Some(SECRET), None, None).await;
    assert_eq!(changes.status(), StatusCode::OK);
    assert!(
        json_body(changes).await["events"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/api/contests/{contest}/changes?after=-1"),
            None,
            Some(SECRET),
            None,
            None
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let linked_badges = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(linked_badges["badges"][0]["role"], "registrar");
    assert_eq!(
        linked_badges["contests"][0]["permissions"],
        json!(["registration"])
    );
    let second_contest = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Second contest')")
        .bind(second_contest)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/access/code",
            Some(
                json!({"kind":"contest","resource_id":second_contest,"code":"second-contest-code"})
            ),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let second_request = json_body(
        call(
            &app,
            "POST",
            "/api/installations/contest-requests",
            Some(json!({"code":"second-contest-code"})),
            Some(SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    let second_decision_path = format!(
        "/api/admin/access/requests/{}/decision",
        second_request["request_id"].as_str().unwrap()
    );
    for invalid in [
        json!([]),
        json!(["other"]),
        json!(["registration", "registration"]),
        Value::Null,
    ] {
        let response = call(
            &app,
            "POST",
            &second_decision_path,
            Some(json!({"kind":"contest","decision":"approved","permissions":invalid})),
            None,
            Some(&cookie),
            Some(&csrf),
        )
        .await;
        assert!(matches!(
            response.status(),
            StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY
        ));
    }
    assert_eq!(
        call(
            &app,
            "POST",
            &second_decision_path,
            Some(json!({"kind":"contest","decision":"approved","permissions":["hall_admission"]})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let two_contests = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(two_contests["contests"].as_array().unwrap().len(), 2);
    assert_eq!(
        two_contests["contests"][0]["permissions"],
        json!(["hall_admission"])
    );
    let registration_path = format!("/api/contests/{contest}/teams/{team}/registrations");
    let first = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"source_revision":1,"base_version":0,"organizer_comment_ack":false,"participant_changes":[],"free_comment":"","received_materials":[]});
    let accepted = call(
        &app,
        "POST",
        &registration_path,
        Some(first),
        Some(SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(json_body(accepted).await["outcome"], "accepted");

    let grants = json_body(
        call(
            &app,
            "GET",
            "/api/admin/access",
            None,
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    let grant_id = grants["grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|grant| grant["resource_id"] == contest.to_string())
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let revoke_path = format!("/api/admin/access/grants/{grant_id}/action");
    let operations_path = format!("/api/contests/{contest}/operations");
    let badge_path = format!("/api/badges/{badge_sheet}/categories");
    let operation = || {
        let id = Uuid::new_v4();
        json!({"operation_id":id,"installation_id":installation,"team_id":team,"kind":"registration.comment",
            "payload":{"operation_id":id,"installation_id":installation,"base_version":1,"free_comment":"Prohibited"}})
    };
    let deferred = operation();
    assert_eq!(
        call(
            &app,
            "POST",
            &operations_path,
            Some(deferred.clone()),
            Some(SECRET),
            None,
            None
        )
        .await
        .status(),
        StatusCode::ACCEPTED
    );
    for (permissions, expected) in [
        (json!([]), StatusCode::BAD_REQUEST),
        (
            json!(["registration", "hall_admission"]),
            StatusCode::NO_CONTENT,
        ),
        (json!(["hall_admission"]), StatusCode::NO_CONTENT),
    ] {
        let response = call(
            &app,
            "POST",
            &revoke_path,
            Some(json!({"kind":"contest","action":"set_permissions","permissions":permissions})),
            None,
            Some(&cookie),
            Some(&csrf),
        )
        .await;
        assert_eq!(response.status(), expected);
        if expected != StatusCode::NO_CONTENT {
            continue;
        }
        let status = json_body(
            call(
                &app,
                "GET",
                "/api/installations/me",
                None,
                Some(SECRET),
                None,
                None,
            )
            .await,
        )
        .await;
        assert_eq!(status["contests"][1]["permissions"], permissions);
        let overview = json_body(
            call(
                &app,
                "GET",
                "/api/admin/access",
                None,
                None,
                Some(&cookie),
                None,
            )
            .await,
        )
        .await;
        assert!(
            overview["grants"]
                .as_array()
                .unwrap()
                .iter()
                .any(|g| g["id"] == grant_id && g["permissions"] == permissions)
        );
        let registration = permissions.as_array().unwrap().len() == 2;
        assert_eq!(
            !status["badges"].as_array().unwrap().is_empty(),
            registration
        );
        assert_eq!(
            call(&app, "GET", &badge_path, None, Some(SECRET), None, None)
                .await
                .status(),
            if registration {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            }
        );
    }
    for path in [
        &snapshot_path,
        &changes_path,
        &format!("/api/contests/{contest}/bootstrap"),
    ] {
        assert_eq!(
            call(&app, "GET", path, None, Some(SECRET), None, None)
                .await
                .status(),
            StatusCode::OK
        );
    }
    for suffix in ["", "/edit", "/comment", "/materials/update"] {
        let body = json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"source_revision":1,
            "base_version":1,"organizer_comment_ack":true,"participant_changes":[],"free_comment":"Prohibited","received_materials":[]});
        let response = call(
            &app,
            "POST",
            &format!("{registration_path}{suffix}"),
            Some(body),
            Some(SECRET),
            None,
            None,
        )
        .await;
        assert_eq!(json_body(response).await["reason"], "permission_denied");
    }
    let batch = [operation(), operation()];
    let batch_result = call(
        &app,
        "POST",
        &format!("{operations_path}/batch"),
        Some(json!({"operations":batch})),
        Some(SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(batch_result.status(), StatusCode::OK);
    for item in std::iter::once(&deferred).chain(&batch) {
        assert!(
            icpc_check_in_backend::operation_intake::process_one(&pool)
                .await
                .unwrap()
        );
        let path = format!("/api/operations/{}", item["operation_id"].as_str().unwrap());
        let receipt =
            json_body(call(&app, "GET", &path, None, Some(SECRET), None, None).await).await;
        assert_eq!(receipt["result"]["reason"], "permission_denied");
    }
    let team_state: (i64, String) =
        sqlx::query_as("SELECT version,free_comment FROM registrations WHERE team_id=$1")
            .bind(team)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(team_state, (1, String::new()));
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM team_events WHERE team_id=$1")
        .bind(team)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(events, 1);
    sqlx::query("INSERT INTO badge_access_grants (id,installation_id,badge_sheet_id,role,granted_by) SELECT $1,$2,$3,'printer',id FROM admin_accounts LIMIT 1")
        .bind(Uuid::new_v4()).bind(installation).bind(badge_sheet).execute(&pool).await.unwrap();
    let direct = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(direct["badges"][0]["role"], "printer");
    assert_eq!(
        call(&app, "GET", &badge_path, None, Some(SECRET), None, None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &revoke_path,
            Some(json!({"kind":"contest","action":"revoke"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(&app, "GET", &snapshot_path, None, Some(SECRET), None, None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    let operation_id = Uuid::new_v4();
    let denied_request = json!({"operation_id":operation_id,"installation_id":installation,"base_version":1,"free_comment":"After revocation"});
    let edit_path = format!("{registration_path}/comment");
    let denied = call(
        &app,
        "POST",
        &edit_path,
        Some(denied_request.clone()),
        Some(SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(denied.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json_body(denied).await["reason"], "permission_denied");
    let saved: Value = sqlx::query(
        "SELECT request_payload, response_payload FROM client_operations WHERE operation_id = $1",
    )
    .bind(operation_id)
    .fetch_one(&pool)
    .await
    .unwrap()
    .get("request_payload");
    assert_eq!(saved["free_comment"], "After revocation");
    let receipt = call(
        &app,
        "POST",
        &edit_path,
        Some(denied_request.clone()),
        Some(SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(json_body(receipt).await["reason"], "permission_denied");

    let restored_request = json_body(
        call(
            &app,
            "POST",
            "/api/installations/contest-requests",
            Some(json!({"code":"fictional-contest-code"})),
            Some(SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    let restored_decision_path = format!(
        "/api/admin/access/requests/{}/decision",
        restored_request["request_id"].as_str().unwrap()
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &restored_decision_path,
            Some(json!({"kind":"contest","decision":"approved"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let old_after_restore = call(
        &app,
        "POST",
        &edit_path,
        Some(denied_request.clone()),
        Some(SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(
        json_body(old_after_restore).await["reason"],
        "permission_denied"
    );
    let new_after_restore = call(&app, "POST", &edit_path,
        Some(json!({"operation_id":Uuid::new_v4(),"installation_id":installation,"base_version":1,"free_comment":"After restored access"})),
        Some(SECRET), None, None).await;
    assert_eq!(json_body(new_after_restore).await["outcome"], "accepted");

    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/access/code",
            Some(json!({"kind":"badges","resource_id":badge_sheet,"code":"fictional-badge-code"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let printer = Uuid::new_v4();
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/installations",
            Some(json!({"installation_id":printer,"display_name":"Alex","secret":PRINTER_SECRET})),
            None,
            None,
            None
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    let badge_request = call(
        &app,
        "POST",
        "/api/installations/badge-requests",
        Some(json!({"code":"fictional-badge-code"})),
        Some(PRINTER_SECRET),
        None,
        None,
    )
    .await;
    assert_eq!(badge_request.status(), StatusCode::CREATED);
    let badge_request_id = json_body(badge_request).await["request_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let printer_status = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(PRINTER_SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert!(printer_status["badges"].as_array().unwrap().is_empty());
    assert_ne!(printer_status["public_code"], status["public_code"]);
    assert_eq!(printer_status["badge_requests"][0]["state"], "pending");
    let badge_decision_path = format!("/api/admin/access/requests/{badge_request_id}/decision");
    assert_eq!(
        call(
            &app,
            "POST",
            &badge_decision_path,
            Some(json!({"kind":"badges","decision":"approved","role":"registrar"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let roles = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(PRINTER_SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(roles["badges"][0]["role"], "registrar");
    assert!(roles["contests"].as_array().unwrap().is_empty());
    assert_eq!(
        call(
            &app,
            "GET",
            &snapshot_path,
            None,
            Some(PRINTER_SECRET),
            None,
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let overview = json_body(
        call(
            &app,
            "GET",
            "/api/admin/access",
            None,
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    let badge_grant_id = overview["grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|grant| grant["kind"] == "badges" && grant["installation_id"] == printer.to_string())
        .unwrap()["id"]
        .as_str()
        .unwrap();
    let promote_path = format!("/api/admin/access/grants/{badge_grant_id}/action");
    assert_eq!(
        call(
            &app,
            "POST",
            &promote_path,
            Some(json!({"kind":"badges","action":"promote_printer"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let promoted = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(PRINTER_SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(promoted["badges"][0]["role"], "printer");
    assert_eq!(
        call(
            &app,
            "POST",
            &promote_path,
            Some(json!({"kind":"badges","action":"demote_registrar"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let demoted = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(PRINTER_SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(demoted["badges"][0]["role"], "registrar");
    let revoke_installation_path = format!("/api/admin/access/installations/{printer}/revoke");
    assert_eq!(
        call(
            &app,
            "POST",
            &revoke_installation_path,
            None,
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let revoked = json_body(
        call(
            &app,
            "GET",
            "/api/installations/me",
            None,
            Some(PRINTER_SECRET),
            None,
            None,
        )
        .await,
    )
    .await;
    assert_eq!(revoked["revoked"], true);
    assert!(revoked["badges"].as_array().unwrap().is_empty());
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/access/code",
            Some(json!({"kind":"contest","resource_id":contest,"code":"Ж"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let access = call(
        &app,
        "GET",
        "/api/admin/access",
        None,
        None,
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(access.headers()[header::CACHE_CONTROL], "no-store");
    let access = json_body(access).await;
    assert_eq!(
        access["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|resource| resource["id"] == contest.to_string())
            .unwrap()["code_value"],
        "Ж"
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/admin/access/code",
            Some(json!({"kind":"badges","resource_id":badge_sheet,"code":"☆"})),
            None,
            Some(&cookie),
            Some(&csrf)
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let access = json_body(
        call(
            &app,
            "GET",
            "/api/admin/access",
            None,
            None,
            Some(&cookie),
            None,
        )
        .await,
    )
    .await;
    assert_eq!(
        access["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|resource| resource["id"] == badge_sheet.to_string())
            .unwrap()["code_value"],
        "☆"
    );
    assert_eq!(
        call(&app, "GET", "/api/admin/access", None, None, None, None)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM installation_access_audit ORDER BY created_at, id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(actions.contains(&"code_rotated".to_owned()));
    assert!(actions.contains(&"request_approved".to_owned()));
    assert!(actions.contains(&"grant_revoked".to_owned()));
    assert!(actions.contains(&"permissions_changed".to_owned()));
    assert!(actions.contains(&"printer_promoted".to_owned()));
    assert!(actions.contains(&"printer_demoted".to_owned()));
    assert!(actions.contains(&"installation_revoked".to_owned()));
}
