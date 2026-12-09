//! Explicit, one-time dry run against the authorized TEST CHECK-IN spreadsheet.
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use icpc_check_in_backend::{
    admin_auth::{AdminConfig, bootstrap_admin},
    app_with_config, migrate, sheets,
};
use serde_json::{Value, json};
use sqlx::{Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "http://127.0.0.1:5173";

async fn post(
    app: &axum::Router,
    path: &str,
    body: Value,
    cookie: Option<&str>,
    csrf: Option<&str>,
) -> (StatusCode, Value, Option<String>) {
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, ORIGIN);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    if let Some(csrf) = csrf {
        request = request.header("x-csrf-token", csrf);
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let cookie = response.headers().get(header::SET_COOKIE).map(|value| {
        value
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    });
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value, cookie)
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL and authorized TEST CHECK-IN; creates/rebuilds only check-in-setup-test"]
async fn initial_copy_uses_source_once_and_binds_distinct_working_tab() {
    let database_url = std::env::var("TEST_DATABASE_URL").unwrap();
    let allowed = std::env::var("CHECKIN_TEST_SPREADSHEET_ID").unwrap();
    let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").unwrap();
    let pool = PgPoolOptions::new().connect(&database_url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let source = sheets::list_tabs(&allowed, &allowed, &credential)
        .await
        .unwrap()
        .into_iter()
        .find(|tab| tab.title == "data-storage")
        .expect("TEST data-storage tab");
    let (_, before) = sheets::read_tab(&allowed, &allowed, source.gid, &credential)
        .await
        .unwrap();
    assert!(before.len() >= 7, "expected fictional source teams");
    let target = sheets::list_tabs(&allowed, &allowed, &credential)
        .await
        .unwrap()
        .into_iter()
        .find(|tab| tab.title == "check-in-setup-test");
    let contest_id = Uuid::new_v4();
    bootstrap_admin(&pool, "setup_test", "strong setup test password")
        .await
        .unwrap();
    let app = app_with_config(
        pool.clone(),
        None,
        AdminConfig::from_origin(Some(ORIGIN.into()))
            .unwrap()
            .with_test_sheets(Some(allowed.clone()), None, Some(credential.clone())),
    );
    let (login_status, login, cookie) = post(
        &app,
        "/api/admin/login",
        json!({"username":"setup_test","password":"strong setup test password"}),
        None,
        None,
    )
    .await;
    assert_eq!(login_status, StatusCode::OK, "{login}");
    let cookie = cookie.unwrap();
    let csrf = login["csrf_token"].as_str().unwrap();
    let config = json!({
        "contest_id": contest_id,
        "contest_name": "T04-05 initial copy test",
        "spreadsheet_url": format!("https://docs.google.com/spreadsheets/d/{allowed}/edit"),
        "source_sheet_gid": source.gid,
        "existing_target_gid": target.as_ref().map(|tab| tab.gid),
        "new_target_title": if target.is_none() {Some("check-in-setup-test")} else {None},
        "columns": {
            "number":"Number", "univ":"Univ", "team":"Team", "con1":"Con1",
            "con2":"Con2", "con3":"Con3", "organizer_comment":"Comment",
            "registration_status":"STATUS", "registration_comment":"REG_COMMENT",
            "material_columns":["TRD","Dictionary"],
            "last_updated":"Last updated", "by_whom":"By whom"
        }
    });
    let (preview_status, preview, _) = post(
        &app,
        "/api/admin/contests/checkin/preview",
        config.clone(),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(preview_status, StatusCode::OK, "{preview}");
    assert_eq!(preview["row_count"], before.len() - 1, "{preview}");
    assert_eq!(preview["problems"], json!([]));
    if target.is_some() {
        let (unconfirmed_status, _, _) = post(
            &app,
            "/api/admin/contests/checkin/apply",
            json!({"config":config,"digest":preview["digest"],
                "confirm_create_columns":true,"confirm_reconfiguration":false,
                "confirm_replace_target":false}),
            Some(&cookie),
            Some(csrf),
        )
        .await;
        assert_eq!(unconfirmed_status, StatusCode::CONFLICT);
    }
    let (apply_status, summary, _) = post(
        &app,
        "/api/admin/contests/checkin/apply",
        json!({"config":config,"digest":preview["digest"],
            "confirm_create_columns":true,"confirm_reconfiguration":false,
            "confirm_replace_target":target.is_some()}),
        Some(&cookie),
        Some(csrf),
    )
    .await;
    assert_eq!(apply_status, StatusCode::OK, "{summary}");
    let binding = sqlx::query(
        "SELECT source_sheet_gid, sheet_gid FROM checkin_bindings WHERE contest_id = $1",
    )
    .bind(contest_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let working_gid: i64 = binding.get("sheet_gid");
    assert_eq!(binding.get::<i64, _>("source_sheet_gid"), source.gid);
    assert_ne!(working_gid, source.gid);
    let (_, working) = sheets::read_tab(&allowed, &allowed, working_gid, &credential)
        .await
        .unwrap();
    assert_eq!(working.len(), before.len());
    let headers = &working[0];
    let author = headers.iter().position(|value| value == "By whom").unwrap();
    let timestamp = headers
        .iter()
        .position(|value| value == "Last updated")
        .unwrap();
    let status = headers.iter().position(|value| value == "STATUS").unwrap();
    let comment = headers
        .iter()
        .position(|value| value == "REG_COMMENT")
        .unwrap();
    let trd = headers.iter().position(|value| value == "TRD").unwrap();
    assert!(working.iter().skip(1).all(|row| row[author] == "initial"));
    assert!(
        working
            .iter()
            .skip(1)
            .all(|row| row[timestamp].contains('T') && row[timestamp].ends_with('Z'))
    );
    assert!(
        working
            .iter()
            .skip(1)
            .all(|row| row[status].is_empty() && row[comment].is_empty() && row[trd] == "FALSE")
    );
    let (_, after) = sheets::read_tab(&allowed, &allowed, source.gid, &credential)
        .await
        .unwrap();
    assert_eq!(after, before);
    let (repeat_status, _, _) = post(
        &app,
        "/api/admin/contests/checkin/preview",
        json!({"contest_id":contest_id,"contest_name":"T04-05 initial copy test",
            "spreadsheet_url":format!("https://docs.google.com/spreadsheets/d/{allowed}/edit"),
            "source_sheet_gid":source.gid,"existing_target_gid":working_gid,
            "new_target_title":null,"columns":{
                "number":"Number","univ":"Univ","team":"Team","con1":"Con1",
                "con2":"Con2","con3":"Con3","organizer_comment":"Comment",
                "registration_status":"STATUS","registration_comment":"REG_COMMENT",
                "material_columns":["TRD","Dictionary"],
                "last_updated":"Last updated","by_whom":"By whom"}}),
        Some(&cookie),
        None,
    )
    .await;
    assert_eq!(repeat_status, StatusCode::CONFLICT);
}
