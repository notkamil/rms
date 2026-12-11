use icpc_check_in_backend::admin_auth::bootstrap_admin;
use sqlx::{Executor, PgPool, postgres::PgPoolOptions};
use std::borrow::Cow;
use uuid::Uuid;

pub async fn legacy_database() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL is required");
    let schema = format!("upgrade_{}", Uuid::new_v4().simple());
    let pool = PgPoolOptions::new()
        .after_connect(move |conn, _| {
            let settings = format!("SET search_path TO {schema}; SET TIME ZONE 'UTC'");
            Box::pin(async move { conn.execute(settings.as_str()).await.map(|_| ()) })
        })
        .connect(&url)
        .await
        .unwrap();
    let (name, major, schema): (String, i32, String) = sqlx::query_as(
        "SELECT current_database(), current_setting('server_version_num')::integer / 10000,
                current_setting('search_path')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(name.ends_with("_test"), "use a disposable *_test database");
    assert_eq!(
        major, 17,
        "migration verification runs against PostgreSQL 17"
    );
    pool.execute(format!("CREATE SCHEMA {schema}").as_str())
        .await
        .unwrap();
    let mut legacy = sqlx::migrate!();
    legacy.migrations = Cow::Owned(
        legacy
            .iter()
            .take_while(|m| m.version < 20261211000001)
            .cloned()
            .collect(),
    );
    legacy.run(&pool).await.unwrap();
    bootstrap_admin(&pool, "legacy", "correct horse battery staple")
        .await
        .unwrap();
    pool.execute(include_str!("../fixtures/pre_team_events.sql"))
        .await
        .unwrap();
    pool
}
