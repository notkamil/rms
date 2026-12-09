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

async fn get(app: &Router, path: &str, cookie: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn post(
    app: &Router,
    path: &str,
    cookie: Option<&str>,
    csrf: Option<&str>,
    payload: Value,
) -> axum::response::Response {
    let mut request = Request::builder()
        .uri(path)
        .method("POST")
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf {
        request = request.header("x-csrf-token", csrf);
    }
    app.clone()
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap()
}

async fn body(response: axum::response::Response) -> Value {
    serde_json::from_slice(&to_bytes(response.into_body(), 1_000_000).await.unwrap()).unwrap()
}

async fn login(app: &Router) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/login")
                .method("POST")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"root","password":"correct horse battery staple"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn seed(pool: &PgPool) -> (Uuid, Uuid) {
    let admin = bootstrap_admin(pool, "root", "correct horse battery staple")
        .await
        .unwrap();
    let sheet = Uuid::new_v4();
    let category = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id,spreadsheet_id,sheet_gid,spreadsheet_url,column_mapping) VALUES ($1,$2,7,$3,'{}'::jsonb)")
        .bind(sheet).bind(format!("TEST_{}", sheet.simple()))
        .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit#gid=7")
        .execute(pool).await.unwrap();
    sqlx::query("INSERT INTO badge_categories (id,badge_sheet_id,name,color_hex) VALUES ($1,$2,'Guest','#ffb916')")
        .bind(category).bind(sheet).execute(pool).await.unwrap();
    for index in 0..55 {
        let id = Uuid::new_v4();
        let name = match index {
            0 => "さくら Example",
            1 => "O'Connor Fictional",
            _ => "Fictional Person",
        };
        sqlx::query("INSERT INTO badge_requests (id,badge_sheet_id,source,category_id,number,name,status,created_at) VALUES ($1,$2,'manual',$3,$4,$5,$6,now() - ($7::int * interval '1 minute'))")
            .bind(id).bind(sheet).bind(category).bind(format!("{index:03}"))
            .bind(name).bind(if index == 2 { "Awaiting pickup" } else { "Pending" })
            .bind(index).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO badge_request_audit (id,badge_request_id,action,after_state) VALUES ($1,$2,'created',$3)")
            .bind(Uuid::new_v4()).bind(id).bind(json!({"status":"Pending","number":format!("{index:03}")}))
            .execute(pool).await.unwrap();
        if index == 0 {
            sqlx::query("INSERT INTO badge_outbox (id,badge_request_id,state,desired_status,last_error) VALUES ($1,$2,'blocked','Pending','Google token /tmp/private/key.json')")
                .bind(Uuid::new_v4()).bind(id).execute(pool).await.unwrap();
        }
    }
    sqlx::query("INSERT INTO badge_catalog_audit (id,badge_sheet_id,actor_id,before_json,after_json) VALUES ($1,$2,$3,'[]'::jsonb,$4)")
        .bind(Uuid::new_v4()).bind(sheet).bind(admin).bind(json!([{"name":"Guest"}]))
        .execute(pool).await.unwrap();
    let first: Uuid = sqlx::query_scalar(
        "SELECT id FROM badge_requests WHERE badge_sheet_id=$1 AND number='000'",
    )
    .bind(sheet)
    .fetch_one(pool)
    .await
    .unwrap();
    (sheet, first)
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a fresh disposable PostgreSQL database"]
async fn admin_badges_are_scoped_and_paginated() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let (sheet, first_request) = seed(&pool).await;
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into())).unwrap(),
    );

    for path in [
        "/api/admin/badges/overview",
        "/api/admin/badges/requests",
        "/api/admin/badges/history",
    ] {
        assert_eq!(
            get(&app, path, None).await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let cookie = login(&app).await;
    let overview_response = get(&app, "/api/admin/badges/overview", Some(&cookie)).await;
    assert_eq!(
        overview_response
            .headers()
            .get(header::CACHE_CONTROL)
            .unwrap(),
        "no-store"
    );
    let overview = body(overview_response).await;
    assert_eq!(overview["sheet"]["id"], sheet.to_string());
    assert_eq!(overview["total_requests"], 55);
    assert_eq!(overview["pending_requests"], 54);
    assert_eq!(overview["awaiting_pickup_requests"], 1);
    assert_eq!(overview["blocked_deliveries"], 1);

    let first = body(get(&app, "/api/admin/badges/requests", Some(&cookie)).await).await;
    assert_eq!(first["requests"].as_array().unwrap().len(), 50);
    assert_eq!(first["requests"][0]["number"], "000");
    let next = &first["next_cursor"];
    let path = format!(
        "/api/admin/badges/requests?before_ms={}&before_id={}",
        next["before_ms"].as_i64().unwrap(),
        next["before_id"].as_str().unwrap()
    );
    let second = body(get(&app, &path, Some(&cookie)).await).await;
    assert_eq!(second["requests"].as_array().unwrap().len(), 5);
    assert!(second["next_cursor"].is_null());
    let japanese = body(
        get(
            &app,
            "/api/admin/badges/requests?search=%E3%81%95%E3%81%8F%E3%82%89",
            Some(&cookie),
        )
        .await,
    )
    .await;
    assert_eq!(japanese["requests"].as_array().unwrap().len(), 1);
    let injection = body(
        get(
            &app,
            "/api/admin/badges/requests?search=%27%20OR%201%3D1%20--",
            Some(&cookie),
        )
        .await,
    )
    .await;
    assert!(injection["requests"].as_array().unwrap().is_empty());
    let filtered = body(
        get(
            &app,
            "/api/admin/badges/requests?status=Awaiting%20pickup",
            Some(&cookie),
        )
        .await,
    )
    .await;
    assert_eq!(filtered["requests"].as_array().unwrap().len(), 1);
    assert_eq!(
        get(
            &app,
            "/api/admin/badges/requests?status=Unknown",
            Some(&cookie)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    let path = format!("/api/admin/badges/requests/{first_request}");
    assert_eq!(
        get(&app, &path, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let detail = body(get(&app, &path, Some(&cookie)).await).await;
    assert_eq!(detail["id"], first_request.to_string());
    assert_eq!(detail["category"]["color_hex"], "#ffb916");
    assert_eq!(detail["history"].as_array().unwrap().len(), 1);
    assert!(!detail.to_string().contains("/tmp/private/key.json"));

    let history = body(get(&app, "/api/admin/badges/history", Some(&cookie)).await).await;
    assert_eq!(history["events"].as_array().unwrap().len(), 50);
    assert!(
        history["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["source"] == "catalog")
    );
    let next = &history["next_cursor"];
    let path = format!(
        "/api/admin/badges/history?before_ms={}&before_id={}",
        next["before_ms"].as_i64().unwrap(),
        next["before_id"].as_str().unwrap()
    );
    let older = body(get(&app, &path, Some(&cookie)).await).await;
    assert_eq!(older["events"].as_array().unwrap().len(), 6);

    let csrf_response = body(get(&app, "/api/admin/session", Some(&cookie)).await).await;
    let csrf = csrf_response["csrf_token"].as_str().unwrap();
    let category: Uuid =
        sqlx::query_scalar("SELECT id FROM badge_categories WHERE badge_sheet_id = $1 LIMIT 1")
            .bind(sheet)
            .fetch_one(&pool)
            .await
            .unwrap();
    let id = Uuid::new_v4();
    let create = json!({"id":id,"category_id":category,"number":"☆007", "name":"Test 姓",
        "surname":"O'Example --", "univ":null, "team":"Example"});
    assert_eq!(
        post(
            &app,
            "/api/admin/badges/requests",
            None,
            Some(csrf),
            create.clone()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(
            &app,
            "/api/admin/badges/requests",
            Some(&cookie),
            None,
            create.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let created = post(
        &app,
        "/api/admin/badges/requests",
        Some(&cookie),
        Some(csrf),
        create.clone(),
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let created = body(created).await;
    assert_eq!(created["status"], "Pending");
    assert_eq!(created["created_by_name"], "admin:root");
    assert_eq!(created["delivery"], "pending");
    assert_eq!(
        post(
            &app,
            "/api/admin/badges/requests",
            Some(&cookie),
            Some(csrf),
            create.clone()
        )
        .await
        .status(),
        StatusCode::OK
    );
    let mut conflicting_create = create.clone();
    conflicting_create["name"] = json!("Changed");
    assert_eq!(
        post(
            &app,
            "/api/admin/badges/requests",
            Some(&cookie),
            Some(csrf),
            conflicting_create
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM badge_request_audit WHERE badge_request_id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);

    let status_path = format!("/api/admin/badges/requests/{id}/status");
    let action_id = Uuid::new_v4();
    let action = json!({"id":action_id,"expected_version":1,"status":"Handed out"});
    assert_eq!(
        post(
            &app,
            &status_path,
            Some(&cookie),
            Some(csrf),
            action.clone()
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    sqlx::query(
        "UPDATE badge_requests SET observed_status = 'Pending', observed_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE badge_outbox SET state = 'delivered', desired_version = 1, delivered_version = 1 WHERE badge_request_id = $1")
        .bind(id).execute(&pool).await.unwrap();
    let changed = post(
        &app,
        &status_path,
        Some(&cookie),
        Some(csrf),
        action.clone(),
    )
    .await;
    assert_eq!(changed.status(), StatusCode::OK);
    let changed = body(changed).await;
    assert_eq!(changed["status"], "Pending");
    assert_eq!(changed["intended_status"], "Handed out");
    assert_eq!(changed["version"], 2);
    assert_eq!(changed["delivery"], "pending");
    assert_eq!(
        post(
            &app,
            &status_path,
            Some(&cookie),
            Some(csrf),
            action.clone()
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        post(
            &app,
            &status_path,
            Some(&cookie),
            Some(csrf),
            json!({"id":Uuid::new_v4(),"expected_version":1,"status":"Rejected"})
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let detail = body(
        get(
            &app,
            &format!("/api/admin/badges/requests/{id}"),
            Some(&cookie),
        )
        .await,
    )
    .await;
    assert_eq!(detail["name"], "Test 姓");
    assert_eq!(detail["history"].as_array().unwrap().len(), 2);
    assert_eq!(detail["history"][1]["actor"], "admin:root");
    let action_actor: Uuid =
        sqlx::query_scalar("SELECT actor_admin_id FROM badge_status_actions WHERE id = $1")
            .bind(action_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let root: Uuid = sqlx::query_scalar("SELECT id FROM admin_accounts WHERE username = 'root'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(action_actor, root);
    let invalid = json!({"id":Uuid::new_v4(),"expected_version":2,"status":"Invalid"});
    assert_eq!(
        post(&app, &status_path, Some(&cookie), Some(csrf), invalid)
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    sqlx::query("UPDATE badge_requests SET observed_status = 'Handed out', observed_at = now() WHERE id = $1")
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query("UPDATE badge_outbox SET state = 'delivered', delivered_version = 2 WHERE badge_request_id = $1")
        .bind(id).execute(&pool).await.unwrap();
    let no_op = json!({"id":Uuid::new_v4(),"expected_version":2,"status":"Handed out"});
    assert_eq!(
        post(&app, &status_path, Some(&cookie), Some(csrf), no_op)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let reopen = json!({"id":Uuid::new_v4(),"expected_version":2,"status":"Pending"});
    let response = post(&app, &status_path, Some(&cookie), Some(csrf), reopen).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body(response).await["intended_status"], "Pending");

    let imported = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_requests (id,badge_sheet_id,source,category_id,name,status,historical) VALUES ($1,$2,'unknown',$3,'Imported','Printed',TRUE)")
        .bind(imported).bind(sheet).bind(category).execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../migrations/20261209000008_backfill_historical_badge_outbox.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let baseline: (String, String, i64) = sqlx::query_as("SELECT o.state, r.observed_status, o.delivered_version FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.id = $1")
        .bind(imported).fetch_one(&pool).await.unwrap();
    assert_eq!(baseline, ("delivered".into(), "Printed".into(), 1));
    let imported_status = format!("/api/admin/badges/requests/{imported}/status");
    let correction = json!({"id":Uuid::new_v4(),"expected_version":1,"status":"Cancelled"});
    assert_eq!(
        post(
            &app,
            &imported_status,
            Some(&cookie),
            Some(csrf),
            correction
        )
        .await
        .status(),
        StatusCode::OK
    );
}
