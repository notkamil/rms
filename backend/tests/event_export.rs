use std::sync::{Arc, Mutex};

use axum::{
    Extension, Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use futures_util::future::BoxFuture;
use icpc_check_in_backend::{
    admin_auth::AdminConfig,
    app_with_config,
    event_export::{EventSheets, Grid},
    migrate,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ORIGIN: &str = "https://admin.example.test";

struct Fixture {
    pool: PgPool,
    contest: Uuid,
    id: String,
    cookie: String,
}

impl Fixture {
    async fn new() -> Self {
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
        let id = format!("TEST_{}", contest.simple());
        let actor = Uuid::new_v4();
        let token = Uuid::new_v4().simple().to_string().repeat(2);
        sqlx::query("INSERT INTO admin_accounts (id, username, password_hash, is_superadmin) VALUES ($1,$2,'unused',false)")
            .bind(actor).bind(format!("admin_{}", actor.simple())).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO admin_sessions (id, admin_id, token_hash, csrf_token, expires_at) VALUES ($1,$2,$3,'csrf',now()+interval '1 hour')")
            .bind(Uuid::new_v4()).bind(actor).bind(format!("{:x}",Sha256::digest(&token))).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO contests (id, name) VALUES ($1,'Contest')")
            .bind(contest)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO teams (id,contest_id,number,source_revision) VALUES ($1,$2,'007',1)",
        )
        .bind(Uuid::new_v4())
        .bind(contest)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO checkin_bindings (contest_id,spreadsheet_id,sheet_gid,source_sheet_gid,spreadsheet_url,column_mapping)
            VALUES ($1,$2,12,9,$3,$4)")
            .bind(contest).bind(&id).bind(format!("https://docs.google.com/spreadsheets/d/{id}/edit#gid=9"))
            .bind(json!({"number":"No.", "univ":"Uni","team":"Team","con1":"A","con2":"B","con3":"C",
            "registration_status":"STATUS","registration_comment":"Comment","material_columns":["TRD"]}))
            .execute(&pool).await.unwrap();
        Self {
            pool,
            contest,
            id,
            cookie: format!("icpc_admin_session={token}"),
        }
    }

    fn app(&self, allowed: &str) -> Router {
        app_with_config(
            self.pool.clone(),
            None,
            AdminConfig::from_origin(Some(ORIGIN.into()))
                .unwrap()
                .with_test_sheets(Some(allowed.into()), None, Some("Cargo.toml".into())),
        )
    }

    async fn preview(
        &self,
        app: &Router,
        columns: Value,
        csrf: &str,
        expected: StatusCode,
    ) -> Value {
        let response = app
            .clone()
            .oneshot(
                Request::post(format!(
                    "/api/admin/contests/{}/event-export/preview",
                    self.contest
                ))
                .header("Content-Type", "application/json")
                .header("Origin", ORIGIN)
                .header("Cookie", &self.cookie)
                .header("X-CSRF-Token", csrf)
                .body(Body::from(json!({"columns":columns}).to_string()))
                .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 100_000).await.unwrap();
        assert_eq!(status, expected, "{}", String::from_utf8_lossy(&body));
        if status.is_success() {
            serde_json::from_slice(&body).unwrap()
        } else {
            Value::Null
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn preview_enforces_csrf_and_checkin_allowlist() {
    let f = Fixture::new().await;
    let app = f.app("different");
    let columns = json!({"HALL_ADMITTED":"Entrance"});
    f.preview(&app, columns.clone(), "bad", StatusCode::FORBIDDEN)
        .await;
    f.preview(&app, columns, "csrf", StatusCode::BAD_REQUEST)
        .await;
}

#[derive(Clone)]
struct Fake {
    id: String,
    sheet: Arc<Mutex<Value>>,
}

impl EventSheets for Fake {
    fn read<'a>(&'a self, id: &'a str, gid: i64) -> BoxFuture<'a, Result<Grid, String>> {
        Box::pin(async move {
            assert_eq!((id, gid), (self.id.as_str(), 12));
            Grid::from_response(self.sheet.lock().unwrap().clone(), gid)
        })
    }
}

fn cell(value: &str) -> Value {
    json!({"userEnteredValue":{"stringValue":value}, "formattedValue":value})
}

impl Fixture {
    fn with_sheet(&self, extra_headers: &[&str]) -> (Router, Fake) {
        let headers = [
            "No.", "Uni", "Team", "A", "B", "C", "STATUS", "Comment", "TRD",
        ]
        .iter()
        .chain(extra_headers)
        .map(|s| cell(s))
        .collect::<Vec<_>>();
        let fake = Fake {
            id: self.id.clone(),
            sheet: Arc::new(Mutex::new(json!({"sheets":[
                {"properties":{"title":"Check-in 2026","sheetId":12,"gridProperties":{"columnCount":26}},
                "data":[{"rowData":[{"values":headers},{"values":[cell("007")]}]}]}
            ]}))),
        };
        let sheets: Arc<dyn EventSheets> = Arc::new(fake.clone());
        (self.app(&self.id).layer(Extension(sheets)), fake)
    }
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn new_and_existing_columns_are_planned_without_changes_or_delivery() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&[]);
    let columns = json!({"HALL_ADMITTED":"Entrance","HALL_ADMITTED_AT":"HALL_ADMITTED_AT","HALL_ADMITTED_BY":"HALL_ADMITTED_BY",
        "DISQUALIFIED":"DISQUALIFIED","DISQUALIFICATION_REASON":"DISQUALIFICATION_REASON"});
    let preview = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    assert_eq!(preview["problems"], json!([]));
    assert_eq!(
        preview["sheet"],
        json!({"gid":12,"title":"Check-in 2026","spreadsheet_id":f.id})
    );
    assert_eq!(preview["team_count"], 1);
    assert_eq!(preview["checkin"]["material_columns"], json!(["TRD"]));
    assert_eq!(
        preview["columns"][0],
        json!({"field":"HALL_ADMITTED","header":"Entrance","column":"J","create":true})
    );
    assert_eq!(preview["columns"][4]["column"], "N");
    assert_eq!(
        preview,
        f.preview(&app, columns.clone(), "csrf", StatusCode::OK)
            .await
    );
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][0]["values"]
        .as_array_mut()
        .unwrap()
        .push(cell("Entrance"));
    let existing = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    assert_eq!(existing["columns"][0]["create"], false);
    assert_ne!(existing["digest"], preview["digest"]);
    let untouched: bool = sqlx::query_scalar(
        "SELECT mapping_version = 1 AND last_checked_at IS NULL
           AND NOT EXISTS(SELECT 1 FROM sheets_outbox WHERE contest_id = $1)
         FROM checkin_bindings WHERE contest_id = $1",
    )
    .bind(f.contest)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(untouched);
    sqlx::query("UPDATE checkin_bindings SET mapping_version=2 WHERE contest_id=$1")
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    let changed = f.preview(&app, columns, "csrf", StatusCode::OK).await;
    assert_ne!(existing["digest"], changed["digest"]);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn preview_blocks_overlaps_duplicate_headers_and_occupied_cells_even_when_formatted_blank() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Entrance", "Author", "Author", "Time"]);
    {
        let mut data = sheet.sheet.lock().unwrap();
        let row = data["sheets"][0]["data"][0]["rowData"][1]["values"]
            .as_array_mut()
            .unwrap();
        row.resize(13, json!({}));
        row[9] =
            json!({"userEnteredValue":{"formulaValue":"=IF(TRUE,\"\",1)"},"formattedValue":""});
        row[12] = json!({"userEnteredValue":{"numberValue":0},"formattedValue":""});
    }
    let columns = json!({"HALL_ADMITTED":"Entrance","HALL_ADMITTED_AT":"Time","HALL_ADMITTED_BY":"Author",
        "DISQUALIFIED":"STATUS","DISQUALIFICATION_REASON":"TRD"});
    let preview = f.preview(&app, columns, "csrf", StatusCode::OK).await;
    let problems = preview["problems"].as_array().unwrap();
    for (code, target) in [
        ("occupied", "J2"),
        ("occupied", "M2"),
        ("invalid_header", "Author"),
        ("overlap", "STATUS"),
        ("overlap", "TRD"),
    ] {
        assert!(
            problems.contains(&json!({"code":code,"target":target})),
            "{problems:?}"
        );
    }
    assert!(!preview.to_string().contains("IF(TRUE"));
    let duplicate = json!({"HALL_ADMITTED":"Flag","DISQUALIFIED":"Flag"});
    let preview = f.preview(&app, duplicate, "csrf", StatusCode::OK).await;
    assert_eq!(
        preview["problems"],
        json!([{"code":"overlap","target":"Flag"}])
    );
    f.preview(
        &app,
        json!({"AUDIT":"Raw"}),
        "csrf",
        StatusCode::UNPROCESSABLE_ENTITY,
    )
    .await;
    f.preview(&app, json!({}), "csrf", StatusCode::BAD_REQUEST)
        .await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn blank_or_rearranged_tab_requires_review_before_any_data_can_be_written() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&[]);
    let columns = json!({"HALL_ADMITTED":"Entrance"});
    {
        let mut data = sheet.sheet.lock().unwrap();
        let rows = data["sheets"][0]["data"][0]["rowData"]
            .as_array_mut()
            .unwrap();
        let mut other = vec![json!({}); 26];
        other[0] = cell("007");
        other[25] = json!({"effectiveValue":{"boolValue":false}});
        rows.push(json!({"values":other}));
    }
    let preview = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    assert_eq!(preview["columns"][0]["column"], "AA");
    assert_eq!(
        preview["problems"],
        json!([{"code":"invalid_team","target":"007"}])
    );

    // Sheets can omit rowData when the entire tab has been cleared.
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0] = json!({});
    let empty = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    assert!(
        empty["problems"]
            .as_array()
            .unwrap()
            .contains(&json!({"code":"invalid_header","target":"No."}))
    );
    sheet.sheet.lock().unwrap()["sheets"][0]["properties"]["sheetId"] = json!(9);
    f.preview(&app, columns, "csrf", StatusCode::BAD_GATEWAY)
        .await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn checkin_uses_exact_displayed_headers_while_event_headers_must_be_literal() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Entrance", "STATUS"]);
    sqlx::query(
        "UPDATE checkin_bindings SET column_mapping = column_mapping || $2 WHERE contest_id = $1",
    )
    .bind(f.contest)
    .bind(json!({"registration_status":"STATUS "}))
    .execute(&f.pool)
    .await
    .unwrap();
    {
        let mut data = sheet.sheet.lock().unwrap();
        let headers = &mut data["sheets"][0]["data"][0]["rowData"][0]["values"];
        headers[0] = json!({"userEnteredValue":{"formulaValue":"=\"No.\""},"formattedValue":"No."});
        headers[6] = cell("STATUS ");
        headers[7] =
            json!({"userEnteredValue":{"formulaValue":"=\"Comment\""},"formattedValue":"Comment"});
    }
    let columns = json!({"HALL_ADMITTED":"Entrance"});
    let legacy = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    assert_eq!(legacy["problems"], json!([]));
    {
        let mut data = sheet.sheet.lock().unwrap();
        let rows = &mut data["sheets"][0]["data"][0]["rowData"];
        rows[0]["values"][9] = json!({"userEnteredValue":{"formulaValue":"=\"Entrance\""},"formattedValue":"Entrance"});
        rows[1]["values"][0] = cell("008");
    }
    let changed = f.preview(&app, columns, "csrf", StatusCode::OK).await;
    assert_eq!(
        changed["problems"],
        json!([
            {"code":"invalid_team","target":"007"},
            {"code":"invalid_header","target":"Entrance"}
        ])
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn existing_and_new_event_columns_cannot_intersect_a_merge() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Entrance"]);
    let columns = json!({"HALL_ADMITTED":"Entrance","HALL_ADMITTED_AT":"Time"});
    sheet.sheet.lock().unwrap()["sheets"][0]["merges"] = json!([
        {"startColumnIndex":7,"endColumnIndex":9,"startRowIndex":1,"endRowIndex":2}
    ]);
    let safe = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    assert_eq!(safe["problems"], json!([]));
    sheet.sheet.lock().unwrap()["sheets"][0]["merges"] = json!([
        {"startColumnIndex":8,"endColumnIndex":10,"startRowIndex":1,"endRowIndex":2},
        {"startColumnIndex":10,"endColumnIndex":12,"startRowIndex":0,"endRowIndex":1}
    ]);
    let blocked = f.preview(&app, columns, "csrf", StatusCode::OK).await;
    assert_ne!(blocked["digest"], safe["digest"]);
    assert_eq!(
        blocked["problems"],
        json!([
            {"code":"merged","target":"J"},{"code":"merged","target":"K"}
        ])
    );
}
