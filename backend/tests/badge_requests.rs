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
use sha2::{Digest, Sha256};
use sqlx::{Row, postgres::PgPoolOptions};
use std::sync::OnceLock;
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";
static SECRET: OnceLock<String> = OnceLock::new();

fn secret() -> &'static str {
    SECRET.get_or_init(|| Uuid::new_v4().simple().to_string().repeat(2))
}

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    authenticated: bool,
) -> axum::response::Response {
    call_as(
        app,
        method,
        path,
        body,
        if authenticated { Some(secret()) } else { None },
    )
    .await
}

async fn call_as(
    app: &Router,
    method: &str,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> axum::response::Response {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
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

async fn response_json(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap()
}

async fn acknowledge_sheet_status(pool: &sqlx::PgPool, id: Uuid, status: &str, version: i64) {
    sqlx::query(
        "UPDATE badge_requests SET observed_status = $2, observed_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE badge_outbox SET state = 'delivered', delivered_version = $2, last_delivered_status = $3, last_delivered_at = now() WHERE badge_request_id = $1")
        .bind(id).bind(version).bind(status).execute(pool).await.unwrap();
}

async fn admin_call(
    app: &Router,
    sheet: Uuid,
    cookie: &str,
    csrf: Option<&str>,
    body: Option<Value>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(format!("/api/admin/badges/{sheet}/categories"))
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, ORIGIN);
    if let Some(csrf) = csrf {
        request = request.header("X-CSRF-Token", csrf);
    }
    if body.is_some() {
        request = request.header(header::CONTENT_TYPE, "application/json");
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

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn manual_creation_is_authorized_idempotent_and_audited() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let mut admin: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM admin_accounts WHERE is_superadmin = true")
            .fetch_optional(&pool)
            .await
            .unwrap();
    if admin.is_none() {
        bootstrap_admin(&pool, "badge-test-root", "correct horse battery staple")
            .await
            .unwrap();
        admin = sqlx::query_scalar("SELECT id FROM admin_accounts WHERE is_superadmin = true")
            .fetch_optional(&pool)
            .await
            .unwrap();
    }
    let admin = admin.unwrap();
    let sheet = Uuid::new_v4();
    let installation = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,'https://docs.google.com/spreadsheets/d/TEST/edit?gid=0',$3)")
        .bind(sheet).bind(format!("TEST_{}", sheet.simple()))
        .bind(json!({"request_id":"Request ID","category":"Category","number":"Number",
            "name":"Name","surname":"Surname","univ":"Univ","team":"Team",
            "status":"Status","source":"Source","created_by":"Created by","contest":"Contest"}))
        .execute(&pool).await.unwrap();
    let category = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order) VALUES ($1,$2,'Contestant','#B72D20',0)")
        .bind(category).bind(sheet).execute(&pool).await.unwrap();
    let app = app_with_config(pool.clone(), None, AdminConfig::from_origin(None).unwrap());
    let path = format!("/api/badges/{sheet}/requests");
    let catalog = format!("/api/badges/{sheet}/categories");
    assert_eq!(
        call(&app, "GET", &catalog, None, false).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/installations",
            Some(json!({
            "installation_id":installation,"display_name":"Alex","secret":secret()
                })),
            false
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    assert_eq!(
        call(&app, "GET", &catalog, None, true).await.status(),
        StatusCode::FORBIDDEN
    );
    sqlx::query("INSERT INTO badge_access_grants (id, installation_id, badge_sheet_id, role, granted_by) VALUES ($1,$2,$3,'printer',$4)")
        .bind(Uuid::new_v4()).bind(installation).bind(sheet).bind(admin)
        .execute(&pool).await.unwrap();
    let categories = response_json(call(&app, "GET", &catalog, None, true).await).await;
    assert_eq!(categories.as_array().unwrap().len(), 1);
    assert_eq!(categories[0]["name"], "Contestant");
    assert_eq!(categories[0]["color_hex"], "#B72D20");

    let id = Uuid::new_v4();
    let request = json!({"id":id,"category_id":category,"number":"007",
        "name":" Avery ","surname":null,"univ":"Northbridge University","team":"Northern Lights"});
    assert_eq!(
        call(
            &app,
            "POST",
            &path,
            Some(json!({"id":Uuid::new_v4(),"category_id":category,
        "name":"  ","surname":""})),
            true
        )
        .await
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let created = call(&app, "POST", &path, Some(request.clone()), true).await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let body = response_json(created).await;
    assert_eq!(body["number"], "007");
    assert_eq!(body["name"], "Avery");
    assert_eq!(body["source"], "manual");
    assert!(
        body["created_by_name"]
            .as_str()
            .is_some_and(|name| name.starts_with("Alex#") && name.len() == 9)
    );
    assert_eq!(body["status"], "Pending");
    assert_eq!(body["delivery"], "pending");
    assert_eq!(
        call(&app, "POST", &path, Some(request.clone()), true)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &path,
            Some(json!({"id":id,"category_id":category,
        "name":"Different"})),
            true
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let listed = response_json(call(&app, "GET", &path, None, true).await).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], id.to_string());
    assert_eq!(
        response_json(call(&app, "GET", &format!("{path}?status=Printed"), None, true).await)
            .await
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        call(&app, "GET", &format!("{path}?status=bogus"), None, true)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let counts = sqlx::query("SELECT (SELECT count(*) FROM badge_requests WHERE id = $1) AS requests, (SELECT count(*) FROM badge_outbox WHERE badge_request_id = $1) AS outbox, (SELECT count(*) FROM badge_request_audit WHERE badge_request_id = $1) AS audit")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts.get::<i64, _>("requests"), 1);
    assert_eq!(counts.get::<i64, _>("outbox"), 1);
    assert_eq!(counts.get::<i64, _>("audit"), 1);

    // The observed Sheet status remains visible while an authorized action waits for delivery.
    sqlx::query(
        "UPDATE badge_requests SET observed_status = 'Pending', observed_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE badge_outbox SET state = 'delivered', delivered_version = 1, last_delivered_status = 'Pending', last_delivered_at = now() WHERE badge_request_id = $1")
        .bind(id).execute(&pool).await.unwrap();
    let requester = Uuid::new_v4();
    let requester_secret = Uuid::new_v4().simple().to_string().repeat(2);
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/installations",
            Some(json!({
                "installation_id": requester, "display_name": "Robin", "secret": requester_secret
            })),
            false
        )
        .await
        .status(),
        StatusCode::CREATED
    );
    sqlx::query("INSERT INTO badge_access_grants (id, installation_id, badge_sheet_id, role, granted_by) VALUES ($1,$2,$3,'registrar',$4)")
        .bind(Uuid::new_v4()).bind(requester).bind(sheet).bind(admin)
        .execute(&pool).await.unwrap();
    let all_path = format!("{path}/all");
    assert_eq!(
        call_as(&app, "GET", &all_path, None, Some(&requester_secret))
            .await
            .status(),
        StatusCode::OK
    );
    let all = response_json(call(&app, "GET", &all_path, None, true).await).await;
    assert!(
        all.as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == id.to_string())
    );

    let action_path = format!("{path}/{id}/actions");
    let action_id = Uuid::new_v4();
    let accept = json!({"id":action_id,"action":"accept","expected_version":1});
    assert_eq!(
        call_as(
            &app,
            "POST",
            &action_path,
            Some(accept.clone()),
            Some(&requester_secret)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let accepted =
        response_json(call(&app, "POST", &action_path, Some(accept.clone()), true).await).await;
    assert_eq!(accepted["status"], "Pending");
    assert_eq!(accepted["intended_status"], "Accepted");
    assert_eq!(accepted["delivery"], "pending");
    assert_eq!(accepted["version"], 2);
    assert_eq!(
        call(&app, "POST", &action_path, Some(accept), true)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &action_path,
            Some(json!({
                "id":action_id,"action":"reject","expected_version":1
            })),
            true
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &action_path,
            Some(json!({
                "id":Uuid::new_v4(),"action":"print_confirm","expected_version":1
            })),
            true
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &action_path,
            Some(json!({
                "id":Uuid::new_v4(),"action":"cancel","expected_version":2
            })),
            true
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM badge_status_actions WHERE badge_request_id = $1"
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    sqlx::query(
        "UPDATE badge_requests SET observed_status = 'Accepted', observed_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE badge_outbox SET state = 'delivered', delivered_version = 2, last_delivered_status = 'Accepted', last_delivered_at = now() WHERE badge_request_id = $1")
        .bind(id).execute(&pool).await.unwrap();
    assert_eq!(
        call_as(
            &app,
            "POST",
            &action_path,
            Some(json!({
                "id":Uuid::new_v4(),"action":"cancel","expected_version":2
            })),
            Some(&requester_secret)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let cancelled = response_json(
        call(
            &app,
            "POST",
            &action_path,
            Some(json!({
                "id":Uuid::new_v4(),"action":"cancel","expected_version":2
            })),
            true,
        )
        .await,
    )
    .await;
    assert_eq!(cancelled["status"], "Accepted");
    assert_eq!(cancelled["intended_status"], "Cancelled");
    assert_eq!(cancelled["delivery"], "pending");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM badge_requests WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );

    let physical_id = Uuid::new_v4();
    let physical = json!({"id":physical_id,"category_id":category,"name":"Taylor"});
    assert_eq!(
        call(&app, "POST", &path, Some(physical), true)
            .await
            .status(),
        StatusCode::CREATED
    );
    acknowledge_sheet_status(&pool, physical_id, "Pending", 1).await;
    let physical_path = format!("{path}/{physical_id}/actions");
    let print = json!({"id":Uuid::new_v4(),"action":"print_confirm","expected_version":1});
    assert_eq!(
        call_as(
            &app,
            "POST",
            &physical_path,
            Some(print.clone()),
            Some(&requester_secret)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "POST", &physical_path, Some(print), true)
            .await
            .status(),
        StatusCode::OK
    );
    acknowledge_sheet_status(&pool, physical_id, "Printed", 2).await;
    for (version, action, result, actor) in [
        (2, "send_to_desk", "Sent to desk", secret()),
        (3, "await_pickup", "Awaiting pickup", secret()),
        (4, "at_desk", "At desk", requester_secret.as_str()),
        (5, "hand_out", "Handed out", requester_secret.as_str()),
    ] {
        let response = call_as(
            &app,
            "POST",
            &physical_path,
            Some(json!({"id":Uuid::new_v4(),"action":action,"expected_version":version})),
            Some(actor),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "{action}");
        let body = response_json(response).await;
        assert_eq!(body["intended_status"], result);
        assert_eq!(
            body["status"],
            match action {
                "send_to_desk" => "Printed",
                "await_pickup" => "Sent to desk",
                "at_desk" => "Awaiting pickup",
                _ => "At desk",
            }
        );
        acknowledge_sheet_status(&pool, physical_id, result, version + 1).await;
    }
    assert_eq!(
        call_as(
            &app,
            "POST",
            &physical_path,
            Some(json!({"id":Uuid::new_v4(),"action":"cancel","expected_version":6})),
            Some(&requester_secret)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let late_cancel = call(
        &app,
        "POST",
        &physical_path,
        Some(json!({"id":Uuid::new_v4(),"action":"cancel","expected_version":6})),
        true,
    )
    .await;
    assert_eq!(late_cancel.status(), StatusCode::OK);
    assert_eq!(
        response_json(late_cancel).await["intended_status"],
        "Cancelled"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM badge_status_actions WHERE badge_request_id = $1"
        )
        .bind(physical_id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        6
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM badge_requests WHERE id = $1")
            .bind(physical_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    let detail = response_json(
        call_as(
            &app,
            "GET",
            &format!("{path}/{physical_id}"),
            None,
            Some(&requester_secret),
        )
        .await,
    )
    .await;
    assert_eq!(detail["status"], "Handed out");
    assert_eq!(detail["intended_status"], "Cancelled");
    assert_eq!(detail["history"].as_array().unwrap().len(), 7);
    assert_eq!(detail["history"][0]["action"], "created");
    assert_eq!(detail["history"][0]["status"], "Pending");
    assert_eq!(detail["history"][5]["status"], "Handed out");
    assert_eq!(detail["history"][6]["status"], "Cancelled");
    assert!(
        detail["history"][6]["actor"]
            .as_str()
            .unwrap()
            .starts_with("Alex#")
    );
    assert!(
        detail["history"][6]["created_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert!(detail["last_updated_at"].as_str().unwrap().ends_with('Z'));
    assert!(detail["by_whom"].as_str().unwrap().starts_with("Alex#"));
    acknowledge_sheet_status(&pool, physical_id, "Cancelled", 7).await;
    sqlx::query("UPDATE badge_requests SET status = 'Printed', observed_status = 'Printed', version = 8, last_updated_by = 'sheets', row_updated_at = now() WHERE id = $1")
        .bind(physical_id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE badge_outbox SET desired_status = 'Printed', last_delivered_status = 'Printed', desired_version = 8, delivered_version = 8 WHERE badge_request_id = $1")
        .bind(physical_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, before_state, after_state) VALUES ($1,$2,'sheet_observed',$3,$4)")
        .bind(Uuid::new_v4()).bind(physical_id)
        .bind(json!({"status":"Cancelled","version":7}))
        .bind(json!({"status":"Printed","version":8,"editor":"unknown"}))
        .execute(&pool).await.unwrap();
    let after_sheet_edit =
        response_json(call(&app, "GET", &format!("{path}/{physical_id}"), None, true).await).await;
    assert_eq!(after_sheet_edit["status"], "Printed");
    assert_eq!(after_sheet_edit["by_whom"], "sheets");
    assert_eq!(after_sheet_edit["history"][7]["status"], "Printed");
    assert_eq!(after_sheet_edit["history"][7]["actor"], "sheets");
    let override_action =
        json!({"id":Uuid::new_v4(),"action":"set_status_pending","expected_version":8});
    assert_eq!(
        call_as(
            &app,
            "POST",
            &physical_path,
            Some(override_action.clone()),
            Some(&requester_secret)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let overridden = call(&app, "POST", &physical_path, Some(override_action), true).await;
    assert_eq!(overridden.status(), StatusCode::OK);
    assert_eq!(
        response_json(overridden).await["intended_status"],
        "Pending"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT action FROM badge_status_actions WHERE badge_request_id = $1 ORDER BY created_at DESC LIMIT 1"
        ).bind(physical_id).fetch_one(&pool).await.unwrap(),
        "set_status_pending"
    );
    assert!(
        after_sheet_edit["history"][7]["created_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );

    sqlx::query("UPDATE badge_access_grants SET revoked_at = now() WHERE installation_id = $1")
        .bind(installation)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        call(
            &app,
            "POST",
            &path,
            Some(json!({"id":Uuid::new_v4(),
        "category_id":category,"surname":"Carter"})),
            true
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    let token = Uuid::new_v4().simple().to_string().repeat(2);
    let token_hash = format!("{:x}", Sha256::digest(token.as_bytes()));
    let csrf = "catalog-test-csrf";
    sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1,$2,$3,$4,now() + interval '1 hour')")
        .bind(Uuid::new_v4()).bind(admin).bind(token_hash).bind(csrf).execute(&pool).await.unwrap();
    let cookie = format!("icpc_admin_session={token}");
    let admin_app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );
    assert_eq!(
        admin_call(&admin_app, sheet, &cookie, None, None)
            .await
            .status(),
        StatusCode::OK
    );
    let second = Uuid::new_v4();
    let desired = json!([
        {"id":category,"name":"Contestant","color_hex":"#B72D20","sort_order":0},
        {"id":second,"name":"Volunteer","color_hex":"#123456","sort_order":1}
    ]);
    assert_eq!(
        admin_call(&admin_app, sheet, &cookie, None, Some(desired.clone()))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    // Catalog mutations require an authorized TEST sheet and credentials. This fixture
    // deliberately has neither, so the endpoint must leave its rows unchanged.
    assert_eq!(
        admin_call(&admin_app, sheet, &cookie, Some(csrf), Some(desired))
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM badge_catalog_audit WHERE badge_sheet_id = $1"
        )
        .bind(sheet)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );

    let spreadsheet_id: String =
        sqlx::query_scalar("SELECT spreadsheet_id FROM badge_sheets WHERE id = $1")
            .bind(sheet)
            .fetch_one(&pool)
            .await
            .unwrap();
    let catalog_app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into()))
            .unwrap()
            .with_test_sheets(
                None,
                Some(spreadsheet_id),
                Some("/unused/test-credential.json".into()),
            ),
    );
    let second = Uuid::new_v4();
    let appended = json!([
        {"id":category,"name":"Contestant","color_hex":"#B72D20","sort_order":0},
        {"id":second,"name":"Volunteer","color_hex":"#123456","sort_order":1}
    ]);
    assert_eq!(
        admin_call(
            &catalog_app,
            sheet,
            &cookie,
            Some(csrf),
            Some(appended.clone())
        )
        .await
        .status(),
        StatusCode::OK
    );
    let revision: (i64, i64) = sqlx::query_as(
        "SELECT catalog_revision, catalog_applied_revision FROM badge_sheets WHERE id = $1",
    )
    .bind(sheet)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(revision, (1, 0));
    let renamed = json!([
        {"id":category,"name":"OLD_Contestant","color_hex":"#B72D20","sort_order":0},
        {"id":second,"name":"Volunteer","color_hex":"#123456","sort_order":1}
    ]);
    assert_eq!(
        admin_call(&catalog_app, sheet, &cookie, Some(csrf), Some(renamed))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        admin_call(
            &catalog_app,
            sheet,
            &cookie,
            Some(csrf),
            Some(json!([appended[0]]))
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT catalog_revision FROM badge_sheets WHERE id = $1")
            .bind(sheet)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
}
