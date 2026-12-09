use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::registration::RegistrationResult;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChangeEvent {
    pub position: i64,
    pub contest_id: Uuid,
    pub team_id: Uuid,
    pub operation_id: Option<Uuid>,
    pub kind: String,
    pub outcome: String,
    pub registration_version: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChangePage {
    pub next_after: i64,
    pub has_more: bool,
    pub resync_required: bool,
    pub events: Vec<ChangeEvent>,
}

pub async fn position(pool: &PgPool) -> Result<i64, String> {
    sqlx::query_scalar("SELECT position FROM change_feed_clock WHERE singleton = TRUE")
        .fetch_one(pool)
        .await
        .map_err(|error| error.to_string())
}

/// The singleton row lock is held until the business transaction commits, so
/// positions follow commit order rather than merely allocation order.
pub async fn append(
    tx: &mut Transaction<'_, Postgres>,
    contest_id: Uuid,
    team_id: Uuid,
    result: &RegistrationResult,
) -> Result<(), String> {
    let position: i64 = sqlx::query_scalar(
        "UPDATE change_feed_clock SET position = position + 1 WHERE singleton = TRUE RETURNING position",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    sqlx::query(
        "INSERT INTO change_events (position, contest_id, team_id, operation_id, outcome, registration_version) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(position)
    .bind(contest_id)
    .bind(team_id)
    .bind(result.operation_id)
    .bind(&result.outcome)
    .bind(result.version)
    .execute(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

pub async fn append_sheet(
    tx: &mut Transaction<'_, Postgres>,
    contest_id: Uuid,
    team_id: Uuid,
    registration_version: i64,
    outcome: &str,
) -> Result<(), String> {
    if !matches!(outcome, "delivered" | "blocked") {
        return Err("invalid Sheets event outcome".into());
    }
    let position: i64 = sqlx::query_scalar(
        "UPDATE change_feed_clock SET position = position + 1 WHERE singleton = TRUE RETURNING position",
    )
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    sqlx::query(
        "INSERT INTO change_events (position, contest_id, team_id, event_kind, outcome, registration_version) \
         VALUES ($1, $2, $3, 'sheets.delivery', $4, $5)",
    )
    .bind(position)
    .bind(contest_id)
    .bind(team_id)
    .bind(outcome)
    .bind(registration_version)
    .execute(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

pub async fn page(
    pool: &PgPool,
    contest_id: Uuid,
    after: i64,
    limit: i64,
) -> Result<ChangePage, String> {
    if after < 0 || !(1..=100).contains(&limit) {
        return Err("invalid change cursor or page size".into());
    }
    let current = position(pool).await?;
    if after > current {
        return Ok(ChangePage {
            next_after: current,
            has_more: false,
            resync_required: true,
            events: Vec::new(),
        });
    }
    let rows = sqlx::query(
        "SELECT e.position, e.contest_id, e.team_id, e.operation_id, COALESCE(o.kind, e.event_kind) AS kind, e.outcome, e.registration_version \
         FROM change_events e LEFT JOIN client_operations o ON o.operation_id = e.operation_id \
         WHERE e.contest_id = $1 AND e.position > $2 ORDER BY e.position LIMIT $3",
    )
    .bind(contest_id)
    .bind(after)
    .bind(limit + 1)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;
    let has_more = rows.len() > limit as usize;
    let events: Vec<ChangeEvent> = rows
        .into_iter()
        .take(limit as usize)
        .map(|row| ChangeEvent {
            position: row.get("position"),
            contest_id: row.get("contest_id"),
            team_id: row.get("team_id"),
            operation_id: row.get("operation_id"),
            kind: row.get("kind"),
            outcome: row.get("outcome"),
            registration_version: row.get("registration_version"),
        })
        .collect();
    Ok(ChangePage {
        next_after: events.last().map_or(after, |event| event.position),
        has_more,
        resync_required: false,
        events,
    })
}
