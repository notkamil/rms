//! Append-only team history. A sequence orders all processes for one team.
//! Registration versions and global sync positions are independent of it.
use serde_json::{Value, json};
use sqlx::{Postgres, Row, Transaction, types::Json};
use uuid::Uuid;

use crate::registration_snapshot::RegistrationSnapshot;

pub struct NewEvent<'a> {
    pub contest_id: Uuid,
    pub team_id: Uuid,
    pub operation_id: Uuid,
    pub kind: &'a str,
    pub actor_kind: &'a str,
    pub actor_id: Uuid,
    pub occurred_at_ms: Option<i64>,
    pub payload: Value,
}

#[derive(Debug, sqlx::FromRow)]
pub struct AppendedEvent {
    pub id: Uuid,
    pub sequence: i64,
}

// Epoch through the final millisecond representable as a four-digit UTC year.
pub(crate) fn valid_occurred_at_ms(ms: i64) -> bool {
    (0..=253_402_300_799_999).contains(&ms)
}

pub async fn append(
    tx: &mut Transaction<'_, Postgres>,
    event: NewEvent<'_>,
) -> Result<AppendedEvent, String> {
    let (contest_id, team_id) = (event.contest_id, event.team_id);
    let export = matches!(
        event.kind,
        "admission.marked"
            | "admission.cancelled"
            | "disqualification.applied"
            | "disqualification.lifted"
    );
    let appended = append_at(tx, event, None).await?;
    if export {
        crate::event_export::enqueue(tx, contest_id, team_id, appended.sequence).await?;
    }
    Ok(appended)
}

async fn append_at(
    tx: &mut Transaction<'_, Postgres>,
    event: NewEvent<'_>,
    intake_position: Option<i64>,
) -> Result<AppendedEvent, String> {
    if event
        .occurred_at_ms
        .is_some_and(|ms| !valid_occurred_at_ms(ms))
    {
        return Err("invalid_occurred_at_ms".into());
    }
    // Lock in a separate statement so a writer waiting for another transaction
    // observes its committed sequence in the subsequent READ COMMITTED query.
    sqlx::query("SELECT id FROM teams WHERE contest_id = $1 AND id = $2 FOR UPDATE")
        .bind(event.contest_id)
        .bind(event.team_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query_as(
        "WITH timing AS (
             SELECT CASE WHEN $9::bigint IS NULL THEN now()
                         ELSE (SELECT created_at FROM operation_intake WHERE position = $9 AND operation_id = $4)
                    END AS received_at
         )
         INSERT INTO team_events (contest_id, team_id, sequence, kind, format_version, operation_id,
                                  actor_kind, actor_id, occurred_at, received_at, time_source, payload)
         SELECT $1, $2, (SELECT COALESCE(max(sequence), 0) + 1 FROM team_events WHERE team_id = $2),
                $3, 1, $4, $5, $6,
                COALESCE(to_timestamp($7::bigint / 1000) + ($7 % 1000) * interval '1 ms', received_at),
                received_at, CASE WHEN $7 IS NULL THEN 'server' ELSE 'device' END, $8
         FROM timing RETURNING id, sequence",
    )
    .bind(event.contest_id)
    .bind(event.team_id)
    .bind(event.kind)
    .bind(event.operation_id)
    .bind(event.actor_kind)
    .bind(event.actor_id)
    .bind(event.occurred_at_ms)
    .bind(event.payload)
    .bind(intake_position)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| e.to_string())
}

/// Capture the accepted projection in the transaction that wrote the receipt,
/// before exposing it to any other writer. Queue receipt time survives retries.
pub(crate) async fn append_registration(
    tx: &mut Transaction<'_, Postgres>,
    operation_id: Uuid,
    occurred_at_ms: Option<i64>,
    intake_position: Option<i64>,
) -> Result<(), String> {
    let row = sqlx::query(
        "SELECT c.kind, s.snapshot
         FROM client_operations c
         JOIN registration_snapshot_v1 s USING (contest_id, team_id)
         WHERE c.operation_id = $1 AND c.outcome = 'accepted'",
    )
    .bind(operation_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    let Json(snapshot): Json<RegistrationSnapshot> =
        row.try_get("snapshot").map_err(|e| e.to_string())?;
    let operation_kind: &str = row.get("kind");
    let kind = if operation_kind == "registration.confirm" {
        "registration.confirmed"
    } else {
        "registration.changed"
    };
    append_at(
        tx,
        NewEvent {
            contest_id: snapshot.contest_id,
            team_id: snapshot.team_id,
            operation_id,
            kind,
            actor_kind: &snapshot.last_changed_by_kind,
            actor_id: snapshot.last_changed_by_id,
            occurred_at_ms,
            payload: json!({"operation_kind": operation_kind, "snapshot": snapshot}),
        },
        intake_position,
    )
    .await?;
    if let Some(position) = intake_position {
        crate::operation_intake::finish_accepted(tx, position, operation_id).await?;
    }
    Ok(())
}
