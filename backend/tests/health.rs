use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use icpc_check_in_backend::{admin_auth::AdminConfig, app_with_config};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

#[tokio::test]
async fn liveness_does_not_depend_on_database_connection() {
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://checkin:checkin@127.0.0.1:1/checkin")
        .expect("valid connection string");
    let config = AdminConfig::from_origin(None).unwrap().with_test_sheets(
        Some("unreachable-checkin".into()),
        Some("unreachable-badges".into()),
        Some("/nonexistent/credentials.json".into()),
    );
    let response = app_with_config(pool, None, config)
        .oneshot(
            Request::builder()
                .uri("/health/live")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn readiness_fails_when_database_is_unavailable() {
    let pool = PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_millis(200))
        .connect_lazy("postgres://checkin:checkin@127.0.0.1:1/checkin")
        .expect("valid connection string");
    let response = icpc_check_in_backend::app(pool)
        .oneshot(
            Request::builder()
                .uri("/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn readiness_succeeds_with_postgres() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let config = AdminConfig::from_origin(None).unwrap().with_test_sheets(
        Some("unreachable-checkin".into()),
        Some("unreachable-badges".into()),
        Some("/nonexistent/credentials.json".into()),
    );
    let response = app_with_config(pool, None, config)
        .oneshot(
            Request::builder()
                .uri("/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
}
