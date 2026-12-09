use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{
    app_with_dev_token,
    import::{ColumnMapping, ImportConfig, parse_rows},
    team_store::{import_teams, snapshot},
};
use sqlx::{Row, postgres::PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn import_is_atomic_idempotent_and_snapshot_preserves_slots() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    icpc_check_in_backend::migrate(&pool).await.unwrap();
    let contest_id = Uuid::new_v4();
    let config = ImportConfig {
        contest_id,
        contest_name: "Import test".into(),
        spreadsheet_url: "https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0".into(),
        sheet_gid: 0,
        source_sheet_gid: None,
        columns: ColumnMapping {
            number: "Number".into(),
            univ: "Univ".into(),
            team: "Team".into(),
            con1: "Con1".into(),
            con2: "Con2".into(),
            con3: "Con3".into(),
            organizer_comment: Some("Comment".into()),
            registration_status: "STATUS".into(),
            registration_comment: "REG_COMMENT".into(),
            last_updated: None,
            by_whom: None,
            material_columns: vec!["TRD".into()],
        },
    };
    let rows: Vec<Vec<String>> = vec![
        vec![
            "Number",
            "Univ",
            "Team",
            "Con1",
            "Con2",
            "Con3",
            "Comment",
            "STATUS",
            "REG_COMMENT",
            "TRD",
        ],
        vec![
            "007",
            "Northbridge",
            "Northern Lights",
            "Avery Carter",
            "",
            "Robin Parker",
            "Bring consent",
            "",
            "",
            "",
        ],
    ]
    .into_iter()
    .map(|row| row.into_iter().map(str::to_owned).collect())
    .collect();
    let teams = parse_rows(&rows, &config.columns).unwrap();
    let preview = import_teams(&pool, &config, "TEST_ID", &teams, false)
        .await
        .unwrap();
    assert!(!preview.already_imported);
    assert!(snapshot(&pool, contest_id).await.unwrap().is_none());
    let applied = import_teams(&pool, &config, "TEST_ID", &teams, true)
        .await
        .unwrap();
    assert_eq!(applied.numbers, vec!["007"]);
    let first = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(first.teams[0].slots[1], None);
    assert_eq!(first.teams[0].organizer_comment, "Bring consent");
    let repeated = import_teams(&pool, &config, "TEST_ID", &teams, true)
        .await
        .unwrap();
    assert!(repeated.already_imported);
    let second = snapshot(&pool, contest_id).await.unwrap().unwrap();
    assert_eq!(second.teams[0].id, first.teams[0].id);
    let mut altered = teams.clone();
    altered[0].source_hash = "changed".into();
    assert!(
        import_teams(&pool, &config, "TEST_ID", &altered, true)
            .await
            .is_err()
    );
    let count: i64 = sqlx::query("SELECT count(*) AS n FROM teams WHERE contest_id = $1")
        .bind(contest_id)
        .fetch_one(&pool)
        .await
        .unwrap()
        .get("n");
    assert_eq!(count, 1);

    let path = format!("/api/dev/contests/{contest_id}/snapshot");
    let unauthorized = app_with_dev_token(pool.clone(), Some("test-secret".into()))
        .oneshot(Request::builder().uri(&path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let response = app_with_dev_token(pool.clone(), Some("test-secret".into()))
        .oneshot(
            Request::builder()
                .uri(&path)
                .header("Authorization", "Bearer test-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    sqlx::query(
        "DELETE FROM team_slots WHERE team_id IN (SELECT id FROM teams WHERE contest_id = $1)",
    )
    .bind(contest_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM teams WHERE contest_id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM checkin_bindings WHERE contest_id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM material_types WHERE contest_id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM contests WHERE id = $1")
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
}
