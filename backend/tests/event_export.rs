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

#[derive(Clone)]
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
    lose_ack: Arc<std::sync::atomic::AtomicBool>,
    during_write: Arc<Mutex<Option<BoxFuture<'static, ()>>>>,
    fail_read: Arc<std::sync::atomic::AtomicBool>,
    fail_write: Arc<std::sync::atomic::AtomicBool>,
    id: String,
    sheet: Arc<Mutex<Value>>,
}

impl EventSheets for Fake {
    fn write<'a>(&'a self, id: &'a str, requests: Vec<Value>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            assert_eq!(id, self.id);
            if self
                .fail_write
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Err("temporary transport failure".into());
            }
            let during_write = self.during_write.lock().unwrap().take();
            if let Some(action) = during_write {
                action.await;
            }
            let mut data = self.sheet.lock().unwrap();
            let tab = &mut data["sheets"][0];
            for request in requests {
                if let Some(append) = request.get("appendDimension") {
                    assert_eq!(append["sheetId"], 12);
                    assert_eq!(append["dimension"], "COLUMNS");
                    let count = &mut tab["properties"]["gridProperties"]["columnCount"];
                    *count = json!(count.as_u64().unwrap() + append["length"].as_u64().unwrap());
                    continue;
                }
                let update = &request["updateCells"];
                assert_eq!(update["start"]["sheetId"], 12);
                assert_eq!(update["fields"], "userEnteredValue");
                let index = update["start"]["columnIndex"].as_u64().unwrap() as usize;
                let row = update["start"]["rowIndex"].as_u64().unwrap() as usize;
                let values = tab["data"][0]["rowData"][row]["values"]
                    .as_array_mut()
                    .unwrap();
                if values.len() <= index {
                    values.resize(index + 1, json!({}))
                }
                let next = &update["rows"][0]["values"][0]["userEnteredValue"];
                assert!(
                    next.is_null()
                        || next["stringValue"].is_string()
                        || next["boolValue"].is_boolean()
                );
                values[index] = if next.is_null() {
                    json!({})
                } else {
                    json!({"userEnteredValue":next,"formattedValue":next["stringValue"].as_str().unwrap_or_default()})
                };
            }
            if self
                .lose_ack
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Err("response lost after applying batch".into());
            }
            Ok(())
        })
    }

    fn read<'a>(&'a self, id: &'a str, gid: i64) -> BoxFuture<'a, Result<Grid, String>> {
        Box::pin(async move {
            assert_eq!((id, gid), (self.id.as_str(), 12));
            if self
                .fail_read
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Err("verification read failed".into());
            }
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
            lose_ack: Default::default(),
            during_write: Default::default(),
            fail_read: Default::default(),
            fail_write: Default::default(),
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

impl Fixture {
    async fn post(&self, app: &Router, subpath: &str, body: Value, status: StatusCode) -> Value {
        let result = app
            .clone()
            .oneshot(
                Request::post(format!("/api/admin/contests/{}/{subpath}", self.contest))
                    .header("Content-Type", "application/json")
                    .header("Origin", ORIGIN)
                    .header("Cookie", &self.cookie)
                    .header("X-CSRF-Token", "csrf")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let actual = result.status();
        let bytes = to_bytes(result.into_body(), 100_000).await.unwrap();
        assert_eq!(actual, status, "{}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    async fn setup(&self, app: &Router, columns: Value) {
        let preview = self
            .preview(app, columns.clone(), "csrf", StatusCode::OK)
            .await;
        assert_eq!(preview["problems"], json!([]));
        let response = self
            .post(
                app,
                "event-export/apply",
                json!({"columns":columns,"digest":preview["digest"]}),
                StatusCode::OK,
            )
            .await;
        assert_eq!(response["columns"], columns);
    }

    async fn act(&self, app: &Router, number: &str, kind: &str, sequence: i64, reason: &str) {
        let team: Uuid =
            sqlx::query_scalar("SELECT id FROM teams WHERE contest_id=$1 AND number=$2")
                .bind(self.contest)
                .bind(number)
                .fetch_one(&self.pool)
                .await
                .unwrap();
        let result = self
            .post(
                app,
                &format!("teams/{team}/actions"),
                json!({"operation_id":Uuid::new_v4(),
            "kind":kind,"observed_sequence":sequence,"confirmed":true,"reason":reason,
            "confirm_unregistered":true,"confirm_repeat":true}),
                StatusCode::OK,
            )
            .await;
        assert_eq!(result["outcome"], "accepted", "{result}");
    }
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn apply_rechecks_target_data_and_binding_before_creating_any_columns() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Entrance"]);
    let columns = json!({"HALL_ADMITTED":"Entrance","DISQUALIFIED":"Ban"});
    let preview = f
        .preview(&app, columns.clone(), "csrf", StatusCode::OK)
        .await;
    let apply = json!({"columns":columns,"digest":preview["digest"]});
    {
        let mut data = sheet.sheet.lock().unwrap();
        let row = data["sheets"][0]["data"][0]["rowData"][1]["values"]
            .as_array_mut()
            .unwrap();
        row.resize(10, json!({}));
        row[9] = json!({"userEnteredValue":{"formulaValue":"=\"\""}});
    }
    f.post(
        &app,
        "event-export/apply",
        apply.clone(),
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][0]["values"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][1]["values"] =
        json!([cell("007")]);
    sqlx::query("UPDATE checkin_bindings SET mapping_version=2 WHERE contest_id=$1")
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    f.post(&app, "event-export/apply", apply, StatusCode::CONFLICT)
        .await;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM event_export_bindings WHERE contest_id=$1")
            .bind(f.contest)
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn accepted_action_enqueues_in_its_transaction_and_replay_does_not() {
    let f = Fixture::new().await;
    let (app, _) = f.with_sheet(&["Ban"]);
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    f.act(&app, "007", "disqualification.apply", 0, "cause")
        .await;
    let version = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT desired_sequence FROM event_export_outbox WHERE contest_id=$1",
        )
        .bind(f.contest)
        .fetch_one(&f.pool)
    };
    assert_eq!(version().await.unwrap(), 1);
    sqlx::query("UPDATE event_export_outbox SET desired_sequence=0 WHERE contest_id=$1")
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    icpc_check_in_backend::team_replay::replay(&mut f.pool.acquire().await.unwrap())
        .await
        .unwrap();
    assert_eq!(version().await.unwrap(), 0);
}

impl Fake {
    fn value(&self, row: usize, col: usize) -> Value {
        self.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][row]["values"][col]["userEnteredValue"].clone()
    }
    async fn sync(&self, f: &Fixture) -> Result<(), String> {
        icpc_check_in_backend::event_export::reconcile(&f.pool, &f.id, self).await
    }
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn delivery_to_unregistered_teams_is_typed_verified_and_retryable() {
    let f = Fixture::new().await;
    sqlx::query("UPDATE contests SET hall_admission_enabled=true WHERE id=$1")
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    let (app, sheet) = f.with_sheet(&["Entrance"]);
    f.act(&app, "007", "admission.mark", 0, "").await;
    f.setup(&app,json!({"HALL_ADMITTED":"Entrance","HALL_ADMITTED_AT":"Time","HALL_ADMITTED_BY":"Who","DISQUALIFIED":"Ban","DISQUALIFICATION_REASON":"Reason"})).await;
    assert_eq!(sheet.value(0, 13), json!({"stringValue":"Reason"}));
    sheet
        .fail_write
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(sheet.sync(&f).await.is_err());
    assert_eq!(sheet.value(1, 9), Value::Null);
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 9), json!({"boolValue":true}));
    assert!(
        sheet.value(1, 10)["stringValue"]
            .as_str()
            .unwrap()
            .ends_with(" UTC+3")
    );
    assert!(
        sheet.value(1, 11)["stringValue"]
            .as_str()
            .unwrap()
            .starts_with("admin:admin_")
    );
    assert_eq!(sheet.value(1, 12), json!({"boolValue":false}));
    assert_eq!(sheet.value(1, 13), Value::Null);
    f.act(&app, "007", "disqualification.apply", 1, "=SUM(1,2)")
        .await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 13), json!({"stringValue":"=SUM(1,2)"}));
    f.act(&app, "007", "disqualification.lift", 2, "reviewed")
        .await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 13), Value::Null);
    assert_eq!(sheet.value(1, 6), Value::Null);
    assert_eq!(sheet.value(1, 7), Value::Null);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sheets_outbox WHERE contest_id=$1")
        .bind(f.contest)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn idle_poll_detects_manual_edit_and_only_pauses_that_team_even_if_already_desired() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban", "DISQUALIFICATION_REASON"]);
    sqlx::query("INSERT INTO teams (id,contest_id,number,source_revision) VALUES ($1,$2,'008',1)")
        .bind(Uuid::new_v4())
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    {
        let mut data = sheet.sheet.lock().unwrap();
        let rows = data["sheets"][0]["data"][0]["rowData"]
            .as_array_mut()
            .unwrap();
        rows.push(json!({"values":[cell("008")]}));
        let one = rows[1]["values"].as_array_mut().unwrap();
        one.resize(11, json!({}));
        one[10] = cell("private");
        one[8] = cell("box");
    }
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    sheet.sync(&f).await.unwrap();
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][1]["values"][9] =
        json!({"userEnteredValue":{"boolValue":true}});
    sheet.sync(&f).await.unwrap();
    f.act(&app, "007", "disqualification.apply", 0, "sensitive")
        .await;
    f.act(&app, "008", "disqualification.apply", 0, "other")
        .await;
    sheet.sync(&f).await.unwrap();
    f.act(&app, "007", "disqualification.lift", 1, "corrected")
        .await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 9), json!({"boolValue":true}));
    assert_eq!(sheet.value(2, 9), json!({"boolValue":true}));
    assert_eq!(sheet.value(1, 10), json!({"stringValue":"private"}));
    assert_eq!(sheet.value(2, 10), Value::Null);
    assert_eq!(sheet.value(1, 8), json!({"stringValue":"box"}));
    let counts:(i64,i64)=sqlx::query_as("SELECT count(*) FILTER (WHERE observed IS NOT NULL),count(*) FILTER (WHERE delivered_sequence=desired_sequence) FROM event_export_outbox WHERE contest_id=$1")
        .bind(f.contest).fetch_one(&f.pool).await.unwrap();
    assert_eq!(counts, (1, 1));
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn action_arriving_during_delivery_stays_queued_even_if_verification_fails() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban"]);
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    let action = f.clone();
    let other = app.clone();
    *sheet.during_write.lock().unwrap() = Some(Box::pin(async move {
        action
            .act(&other, "007", "disqualification.apply", 0, "decision")
            .await;
    }));
    sheet.sync(&f).await.unwrap();
    let queued: (i64, i64) = sqlx::query_as(
        "SELECT desired_sequence,delivered_sequence FROM event_export_outbox WHERE contest_id=$1",
    )
    .bind(f.contest)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(queued, (1, 0));
    let fail = sheet.fail_read.clone();
    *sheet.during_write.lock().unwrap() = Some(Box::pin(async move {
        fail.store(true, std::sync::atomic::Ordering::Relaxed);
    }));
    assert!(sheet.sync(&f).await.is_err());
    assert_eq!(sheet.value(1, 9), json!({"boolValue":true}));
    sheet.sync(&f).await.unwrap();
    let queued:(i64,i64)=sqlx::query_as("SELECT desired_sequence,delivered_sequence FROM event_export_outbox WHERE contest_id=$1 AND observed IS NULL")
        .bind(f.contest).fetch_one(&f.pool).await.unwrap();
    assert_eq!(queued, (1, 1));
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn cancelled_admission_clears_author_and_time_and_repeat_uses_current_offset() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&[]);
    sqlx::query("UPDATE contests SET hall_admission_enabled=true WHERE id=$1")
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    f.setup(
        &app,
        json!({"HALL_ADMITTED":"Admission","HALL_ADMITTED_AT":"Time","HALL_ADMITTED_BY":"Who"}),
    )
    .await;
    f.act(&app, "007", "admission.mark", 0, "").await;
    sheet.sync(&f).await.unwrap();
    let first = sheet.value(1, 10);
    sqlx::query("UPDATE display_time_settings SET offset_minutes=345")
        .execute(&f.pool)
        .await
        .unwrap();
    f.act(&app, "007", "admission.mark", 1, "").await;
    sheet.sync(&f).await.unwrap();
    let second = sheet.value(1, 10);
    assert_ne!(second, first);
    assert!(
        second["stringValue"]
            .as_str()
            .unwrap()
            .ends_with(" UTC+5:45")
    );
    sqlx::query("UPDATE display_time_settings SET offset_minutes=180")
        .execute(&f.pool)
        .await
        .unwrap();
    f.act(&app, "007", "admission.cancel", 2, "mistake").await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 9), json!({"boolValue":false}));
    assert_eq!(sheet.value(1, 10), Value::Null);
    assert_eq!(sheet.value(1, 11), Value::Null);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn a_failed_write_does_not_authorize_a_manual_edit_that_matches_an_old_desired_value() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban"]);
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    sheet.sync(&f).await.unwrap();
    f.act(&app, "007", "disqualification.apply", 0, "decision")
        .await;
    sheet
        .fail_write
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(sheet.sync(&f).await.is_err());
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][1]["values"][9] =
        json!({"userEnteredValue":{"boolValue":true}});
    f.act(&app, "007", "disqualification.lift", 1, "corrected")
        .await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 9), json!({"boolValue":true}));
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn moving_an_event_header_onto_a_blank_checkin_output_blocks_all_writes() {
    let f = Fixture::new().await;
    sqlx::query("UPDATE contests SET hall_admission_enabled=true WHERE id=$1")
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    let (app, sheet) = f.with_sheet(&["HALL_ADMITTED_AT"]);
    f.setup(&app, json!({"HALL_ADMITTED_AT":"HALL_ADMITTED_AT"}))
        .await;
    sheet.sync(&f).await.unwrap();
    f.act(&app, "007", "admission.mark", 0, "").await;
    {
        let mut data = sheet.sheet.lock().unwrap();
        let headers = &mut data["sheets"][0]["data"][0]["rowData"][0]["values"];
        headers[6] = cell("HALL_ADMITTED_AT");
        headers[9] = json!({});
    }
    assert!(sheet.sync(&f).await.is_err());
    assert_eq!(sheet.value(1, 6), Value::Null);
    {
        let mut data = sheet.sheet.lock().unwrap();
        let headers = &mut data["sheets"][0]["data"][0]["rowData"][0]["values"];
        headers[6] = cell("STATUS");
        headers[9] = cell("HALL_ADMITTED_AT");
        headers.as_array_mut().unwrap().push(cell("TRD"));
    }
    assert!(sheet.sync(&f).await.is_err());
    assert_eq!(sheet.value(1, 9), Value::Null);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn an_applied_batch_with_lost_acknowledgement_pauses_instead_of_assuming_ownership() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban"]);
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    sheet
        .lose_ack
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(sheet.sync(&f).await.is_err());
    assert_eq!(sheet.value(1, 9), json!({"boolValue":false}));
    sheet.sync(&f).await.unwrap();
    f.act(&app, "007", "disqualification.apply", 0, "decision")
        .await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 9), json!({"boolValue":false}));
    let paused:bool=sqlx::query_scalar("SELECT observed IS NOT NULL AND confirmed IS NULL FROM event_export_outbox WHERE contest_id=$1")
        .bind(f.contest).fetch_one(&f.pool).await.unwrap();
    assert!(paused);
}

impl Fixture {
    async fn status(&self, app: &Router) -> Value {
        let response = app
            .clone()
            .oneshot(
                Request::get(format!("/api/admin/contests/{}/event-export", self.contest))
                    .header("Cookie", &self.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        serde_json::from_slice(&to_bytes(response.into_body(), 100_000).await.unwrap()).unwrap()
    }

    async fn restore(&self, app: &Router, conflict: &Value, expected: StatusCode) {
        self.post(
            app,
            &format!(
                "event-export/{}/restore",
                conflict["team_id"].as_str().unwrap()
            ),
            json!({"digest":conflict["digest"],"confirmed":true}),
            expected,
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn restore_rechecks_the_observation_and_uses_the_current_decision_for_only_one_team() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban", "Reason"]);
    sqlx::query("INSERT INTO teams (id,contest_id,number,source_revision) VALUES ($1,$2,'008',1)")
        .bind(Uuid::new_v4())
        .bind(f.contest)
        .execute(&f.pool)
        .await
        .unwrap();
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"]
        .as_array_mut()
        .unwrap()
        .push(json!({"values":[cell("008")]}));
    f.setup(
        &app,
        json!({"DISQUALIFIED":"Ban","DISQUALIFICATION_REASON":"Reason"}),
    )
    .await;
    assert_eq!(f.status(&app).await["pending"], 2);
    sheet.sync(&f).await.unwrap();
    {
        let mut data = sheet.sheet.lock().unwrap();
        let rows = &mut data["sheets"][0]["data"][0]["rowData"];
        rows[1]["values"][9] = cell("review me");
        rows[1]["values"][6] = cell("REGISTRED");
        rows[2]["values"][9] = cell("other team");
    }
    sheet.sync(&f).await.unwrap();
    let page = f.status(&app).await;
    assert_eq!(page["pending"], 0);
    let first = &page["paused"][0];
    assert_eq!(first["number"], "007");
    assert_eq!(
        first["confirmed"]["DISQUALIFIED"],
        json!({"boolValue":false})
    );
    assert_eq!(
        first["observed"]["DISQUALIFIED"],
        json!({"stringValue":"review me"})
    );
    assert_eq!(first["desired"]["DISQUALIFIED"], json!({"boolValue":false}));
    assert_eq!(page["paused"][1]["number"], "008");
    f.post(
        &app,
        &format!(
            "event-export/{}/restore",
            first["team_id"].as_str().unwrap()
        ),
        json!({"digest":first["digest"],"confirmed":false}),
        StatusCode::BAD_REQUEST,
    )
    .await;
    f.act(&app, "007", "disqualification.apply", 0, "=new decision")
        .await;
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][1]["values"][9] =
        cell("changed again");
    f.restore(&app, first, StatusCode::CONFLICT).await;
    assert_eq!(sheet.value(1, 9), json!({"stringValue":"changed again"}));
    let latest = &f.status(&app).await["paused"][0];
    assert_ne!(latest["digest"], first["digest"]);
    assert_eq!(
        latest["observed"]["DISQUALIFIED"],
        json!({"stringValue":"changed again"})
    );
    assert_eq!(
        latest["desired"]["DISQUALIFICATION_REASON"],
        json!({"stringValue":"=new decision"})
    );
    f.restore(&app, first, StatusCode::CONFLICT).await;
    sheet
        .fail_write
        .store(true, std::sync::atomic::Ordering::Relaxed);
    f.restore(&app, latest, StatusCode::BAD_GATEWAY).await;
    assert_eq!(f.status(&app).await["paused"][0], *latest);
    f.restore(&app, latest, StatusCode::OK).await;
    assert_eq!(sheet.value(1, 9), json!({"boolValue":true}));
    assert_eq!(sheet.value(1, 10), json!({"stringValue":"=new decision"}));
    assert_eq!(sheet.value(1, 6), json!({"stringValue":"REGISTRED"}));
    assert_eq!(sheet.value(2, 9), json!({"stringValue":"other team"}));
    assert_eq!(f.status(&app).await["paused"][0]["number"], "008");
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM team_events WHERE contest_id=$1")
        .bind(f.contest)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(events, 1);
    f.act(&app, "007", "disqualification.lift", 1, "fixed")
        .await;
    sheet.sync(&f).await.unwrap();
    assert_eq!(sheet.value(1, 9), json!({"boolValue":false}));
    assert_eq!(sheet.value(1, 10), Value::Null);
    assert_eq!(sheet.value(2, 9), json!({"stringValue":"other team"}));
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn unverified_initial_write_requires_explicit_recovery_and_valid_checkin_headers() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban"]);
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    sheet
        .lose_ack
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(sheet.sync(&f).await.is_err());
    sheet.sync(&f).await.unwrap();
    let conflict = &f.status(&app).await["paused"][0];
    assert_eq!(conflict["number"], "007");
    assert!(conflict["confirmed"].is_null());
    f.act(&app, "007", "disqualification.apply", 0, "after review")
        .await;
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][0]["values"][6] =
        cell("missing");
    f.restore(&app, conflict, StatusCode::UNPROCESSABLE_ENTITY)
        .await;
    assert_eq!(sheet.value(1, 9), json!({"boolValue":false}));
    sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][0]["values"][6] = cell("STATUS");
    f.restore(&app, conflict, StatusCode::OK).await;
    assert_eq!(sheet.value(1, 9), json!({"boolValue":true}));
    assert_eq!(f.status(&app).await["paused"], json!([]));
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL"]
async fn repeated_identical_edit_needs_its_own_approval_and_a_failed_verification_stays_paused() {
    let f = Fixture::new().await;
    let (app, sheet) = f.with_sheet(&["Ban"]);
    f.setup(&app, json!({"DISQUALIFIED":"Ban"})).await;
    sheet.sync(&f).await.unwrap();
    let edit = || {
        sheet.sheet.lock().unwrap()["sheets"][0]["data"][0]["rowData"][1]["values"][9] =
            cell("review")
    };
    edit();
    sheet.sync(&f).await.unwrap();
    let first = &f.status(&app).await["paused"][0];
    f.restore(&app, first, StatusCode::OK).await;
    edit();
    sheet.sync(&f).await.unwrap();
    f.restore(&app, first, StatusCode::CONFLICT).await;
    assert_eq!(sheet.value(1, 9), json!({"stringValue":"review"}));
    let second = &f.status(&app).await["paused"][0];
    let fail = sheet.fail_read.clone();
    *sheet.during_write.lock().unwrap() = Some(Box::pin(async move {
        fail.store(true, std::sync::atomic::Ordering::Relaxed);
    }));
    f.restore(&app, second, StatusCode::BAD_GATEWAY).await;
    assert_eq!(f.status(&app).await["paused"][0], *second);
    f.restore(&app, second, StatusCode::CONFLICT).await;
    let updated = &f.status(&app).await["paused"][0];
    assert_eq!(
        updated["observed"]["DISQUALIFIED"],
        json!({"boolValue":false})
    );
    f.restore(&app, updated, StatusCode::OK).await;
    assert_eq!(f.status(&app).await["paused"], json!([]));
}
