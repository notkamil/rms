use icpc_check_in_backend::{change_feed, migrate, registration::RegistrationResult};
use sqlx::{PgPool, postgres::PgPoolOptions};
use uuid::Uuid;

async fn fixture(pool: &PgPool, number: &str) -> (Uuid, Uuid, Uuid) {
    let contest = Uuid::new_v4();
    let team = Uuid::new_v4();
    let operation = Uuid::new_v4();
    sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Change feed test')")
        .bind(contest)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1,$2,$3,1)")
        .bind(team)
        .bind(contest)
        .bind(number)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO client_operations (operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,$2,$3,$4,'registration.confirm','fixture','{}','accepted','{}')")
        .bind(operation).bind(Uuid::new_v4()).bind(contest).bind(team).execute(pool).await.unwrap();
    (contest, team, operation)
}

fn accepted(operation_id: Uuid) -> RegistrationResult {
    RegistrationResult {
        operation_id,
        outcome: "accepted".into(),
        registration_id: None,
        version: Some(1),
        status: None,
        current_source_revision: None,
        reason: None,
        conflict_id: None,
    }
}

#[tokio::test]
#[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
async fn rolled_back_event_does_not_advance_cursor_and_pages_are_contest_scoped() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
    let pool = PgPoolOptions::new().connect(&url).await.unwrap();
    let database_name: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database_name.ends_with("_test"));
    migrate(&pool).await.unwrap();

    let (contest_a, team_a, operation_a) = fixture(&pool, "007").await;
    let (contest_b, team_b, operation_b) = fixture(&pool, "007").await;
    let mut rolled_back = pool.begin().await.unwrap();
    change_feed::append(&mut rolled_back, contest_a, team_a, &accepted(operation_a))
        .await
        .unwrap();
    rolled_back.rollback().await.unwrap();
    assert!(
        change_feed::page(&pool, contest_a, 0, 10)
            .await
            .unwrap()
            .events
            .is_empty()
    );

    let mut first = pool.begin().await.unwrap();
    change_feed::append(&mut first, contest_a, team_a, &accepted(operation_a))
        .await
        .unwrap();
    first.commit().await.unwrap();
    let mut other = pool.begin().await.unwrap();
    change_feed::append(&mut other, contest_b, team_b, &accepted(operation_b))
        .await
        .unwrap();
    other.commit().await.unwrap();

    let operation_a2 = Uuid::new_v4();
    sqlx::query("INSERT INTO client_operations (operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,$2,$3,$4,'registration.confirm','fixture','{}','accepted','{}')")
        .bind(operation_a2).bind(Uuid::new_v4()).bind(contest_a).bind(team_a).execute(&pool).await.unwrap();
    let mut third = pool.begin().await.unwrap();
    change_feed::append(&mut third, contest_a, team_a, &accepted(operation_a2))
        .await
        .unwrap();
    third.commit().await.unwrap();

    let first_page = change_feed::page(&pool, contest_a, 0, 1).await.unwrap();
    assert_eq!(first_page.events[0].position, 1);
    assert!(first_page.has_more);
    let second_page = change_feed::page(&pool, contest_a, first_page.next_after, 1)
        .await
        .unwrap();
    assert_eq!(second_page.events[0].position, 3);
    assert_eq!(second_page.events[0].operation_id, Some(operation_a2));
    assert!(!second_page.has_more);
    assert_eq!(
        change_feed::page(&pool, contest_b, 0, 10)
            .await
            .unwrap()
            .events[0]
            .position,
        2
    );
    assert!(
        change_feed::page(&pool, contest_a, second_page.next_after, 10)
            .await
            .unwrap()
            .events
            .is_empty()
    );
    let stale = change_feed::page(&pool, contest_a, 99, 10).await.unwrap();
    assert!(stale.resync_required);
    assert!(stale.events.is_empty());
    assert_eq!(stale.next_after, 3);
}
