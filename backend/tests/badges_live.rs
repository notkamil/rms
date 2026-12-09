//! Explicit opt-in test; touches only the configured TEST BADGES spreadsheet.
use icpc_check_in_backend::{badge_outbox, badge_sheet_migration, migrate, sheets};
use sqlx::{Row, postgres::PgPoolOptions};
use uuid::Uuid;

const REQUEST_ID: &str = "c118ef49-6484-4eb9-af62-4c7350d1b746";
const SHEET_ID: &str = "a1f7eedc-982b-4acd-a667-c8c227bad9a8";
const CATEGORY_ID: &str = "74bdc5f7-27f4-41da-b3e0-16685ca329d4";

#[tokio::test]
#[ignore = "updates only the authorized TEST BADGES queue rules; requires service-account access"]
async fn nine_status_rules_preserve_existing_queue_rows() {
    let allowed = std::env::var("BADGES_TEST_SPREADSHEET_ID").unwrap();
    let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").unwrap();
    let database_url = std::env::var("DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new().connect(&database_url).await.unwrap();
    let categories: Vec<(String, String)> = sqlx::query_as(
        "SELECT c.name, c.color_hex FROM badge_categories c JOIN badge_sheets b ON b.id = c.badge_sheet_id WHERE b.spreadsheet_id = $1 ORDER BY c.sort_order, c.name",
    )
    .bind(&allowed)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        !categories.is_empty(),
        "authorized TEST queue must have a category catalog"
    );
    let gid = sheets::list_tabs(&allowed, &allowed, &credential)
        .await
        .unwrap()
        .into_iter()
        .find(|tab| tab.title == "queue")
        .unwrap()
        .gid;
    let before = sheets::read_tab(&allowed, &allowed, gid, &credential)
        .await
        .unwrap()
        .1;
    badge_sheet_migration::ensure_queue_rules(
        &allowed,
        &allowed,
        gid,
        "Category",
        "Status",
        &categories,
        &credential,
    )
    .await
    .unwrap();
    let after = sheets::read_tab(&allowed, &allowed, gid, &credential)
        .await
        .unwrap()
        .1;
    assert_eq!(before, after);
}

#[tokio::test]
#[ignore = "requires the authorized TEST BADGES sheet, service account, and disposable TEST_DATABASE_URL"]
async fn manual_request_is_appended_once_as_pending_with_text_number() {
    let allowed = std::env::var("BADGES_TEST_SPREADSHEET_ID").unwrap();
    let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").unwrap();
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.ends_with("_test"));
    migrate(&pool).await.unwrap();
    let sheet_id = Uuid::parse_str(SHEET_ID).unwrap();
    let category_id = Uuid::parse_str(CATEGORY_ID).unwrap();
    let request_id = Uuid::parse_str(REQUEST_ID).unwrap();
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,$3,$4) ON CONFLICT (id) DO NOTHING")
        .bind(sheet_id).bind(&allowed)
        .bind(format!("https://docs.google.com/spreadsheets/d/{allowed}/edit?gid=0"))
        .bind(badge_sheet_migration::default_mapping())
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex) VALUES ($1,$2,'Guest','#FFB916') ON CONFLICT (id) DO NOTHING")
        .bind(category_id).bind(sheet_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_requests (id, badge_sheet_id, source, category_id, number, name, surname, status, created_by_name, request_hash) VALUES ($1,$2,'manual',$3,'007','Talia','Hale','Pending','Fixture volunteer','live-test') ON CONFLICT (id) DO NOTHING")
        .bind(request_id).bind(sheet_id).bind(category_id).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO badge_outbox (id, badge_request_id) VALUES ($1,$2) ON CONFLICT (badge_request_id) DO NOTHING")
        .bind(Uuid::new_v4()).bind(request_id).execute(&pool).await.unwrap();
    assert!(
        badge_outbox::process_one_google(&pool, &allowed, &credential)
            .await
            .unwrap()
    );
    let state: String =
        sqlx::query_scalar("SELECT state FROM badge_outbox WHERE badge_request_id = $1")
            .bind(request_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(state, "delivered");
    badge_outbox::poll_google(&pool, &allowed, &credential)
        .await
        .unwrap();
    assert!(
        !badge_outbox::process_one_google(&pool, &allowed, &credential)
            .await
            .unwrap()
    );
    let (_, rows) = sheets::read_tab(&allowed, &allowed, 0, &credential)
        .await
        .unwrap();
    let headers = &rows[0];
    let index = |name: &str| headers.iter().position(|header| header == name).unwrap();
    let matching: Vec<_> = rows
        .iter()
        .skip(1)
        .filter(|row| {
            row.get(index("Request ID"))
                .is_some_and(|value| value == REQUEST_ID)
        })
        .collect();
    assert_eq!(matching.len(), 1);
    let row = matching[0];
    assert_eq!(row[index("Number")], "007");
    assert_eq!(row[index("Status")], "Pending");
    assert_eq!(row[index("Name")], "Talia");
    assert_eq!(row[index("Surname")], "Hale");
    let recorded =
        sqlx::query("SELECT status, observed_status, number FROM badge_requests WHERE id = $1")
            .bind(request_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(recorded.get::<String, _>("number"), "007");
    assert_eq!(recorded.get::<String, _>("status"), "Pending");
    assert_eq!(
        recorded
            .get::<Option<String>, _>("observed_status")
            .as_deref(),
        Some("Pending")
    );
}
