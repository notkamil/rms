use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::time::Duration;
use uuid::Uuid;

use crate::{
    registration::{self, ConfirmRegistration, RegistrationResult},
    registration_conflicts::RegistrationSnapshot,
    registration_update::{self, UpdateKind, UpdateRegistration},
};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct IntakeRequest {
    pub operation_id: Uuid,
    pub installation_id: Uuid,
    pub team_id: Uuid,
    pub kind: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IntakeReceipt {
    pub operation_id: Uuid,
    pub state: String,
    pub result: Option<RegistrationResult>,
}

#[derive(Debug, Deserialize)]
pub struct IntakeBatchRequest {
    pub operations: Vec<IntakeRequest>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IntakeBatchItem {
    pub operation_id: Uuid,
    pub state: String,
    pub result: Option<RegistrationResult>,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct IntakeBatchReceipt {
    pub results: Vec<IntakeBatchItem>,
}

#[derive(Debug)]
pub enum IntakeError {
    Invalid,
    Reused,
    Overloaded,
    Storage(String),
}

impl From<sqlx::Error> for IntakeError {
    fn from(error: sqlx::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

fn validate(request: &IntakeRequest) -> Result<(), IntakeError> {
    let (operation_id, installation_id) = match request.kind.as_str() {
        "registration.confirm" => {
            let body: ConfirmRegistration = serde_json::from_value(request.payload.clone())
                .map_err(|_| IntakeError::Invalid)?;
            (body.operation_id, body.installation_id)
        }
        "registration.edit" | "materials.update" | "registration.comment" => {
            let body: UpdateRegistration = serde_json::from_value(request.payload.clone())
                .map_err(|_| IntakeError::Invalid)?;
            (body.operation_id, body.installation_id)
        }
        _ => return Err(IntakeError::Invalid),
    };
    if operation_id != request.operation_id || installation_id != Some(request.installation_id) {
        return Err(IntakeError::Invalid);
    }
    for key in ["before_snapshot", "after_snapshot"] {
        if let Some(value) = request.payload.get(key) {
            serde_json::from_value::<RegistrationSnapshot>(value.clone())
                .map_err(|_| IntakeError::Invalid)?;
        }
    }
    Ok(())
}

fn hash(contest_id: Uuid, request: &IntakeRequest) -> String {
    let value = serde_json::json!({ "contest_id": contest_id, "request": request });
    format!("{:x}", Sha256::digest(value.to_string().as_bytes()))
}

fn read_receipt(row: &sqlx::postgres::PgRow) -> Result<IntakeReceipt, IntakeError> {
    let result = row
        .get::<Option<serde_json::Value>, _>("response_payload")
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| IntakeError::Storage(error.to_string()))?;
    Ok(IntakeReceipt {
        operation_id: row.get("operation_id"),
        state: row.get("state"),
        result,
    })
}

/// The singleton clock lock serializes intake positions until the transaction commits.
pub async fn enqueue(
    pool: &PgPool,
    contest_id: Uuid,
    request: &IntakeRequest,
) -> Result<IntakeReceipt, IntakeError> {
    validate(request)?;
    let request_hash = hash(contest_id, request);
    let mut tx = pool.begin().await?;
    let existing = sqlx::query("SELECT operation_id, request_hash, state, response_payload FROM operation_intake WHERE operation_id = $1")
        .bind(request.operation_id).fetch_optional(&mut *tx).await?;
    if let Some(row) = existing {
        if row.get::<String, _>("request_hash") != request_hash {
            return Err(IntakeError::Reused);
        }
        return read_receipt(&row);
    }

    let position: i64 = sqlx::query_scalar("UPDATE operation_intake_clock SET position = position + 1 WHERE singleton = TRUE RETURNING position")
        .fetch_one(&mut *tx).await?;
    // A concurrent request may have committed while this transaction waited for the clock.
    let existing = sqlx::query("SELECT operation_id, request_hash, state, response_payload FROM operation_intake WHERE operation_id = $1")
        .bind(request.operation_id).fetch_optional(&mut *tx).await?;
    if let Some(row) = existing {
        if row.get::<String, _>("request_hash") != request_hash {
            return Err(IntakeError::Reused);
        }
        return read_receipt(&row);
    }
    let already_processed: Option<Uuid> =
        sqlx::query_scalar("SELECT operation_id FROM client_operations WHERE operation_id = $1")
            .bind(request.operation_id)
            .fetch_optional(&mut *tx)
            .await?;
    if already_processed.is_some() {
        return Err(IntakeError::Reused);
    }
    if let Some(value) = request.payload.get("occurred_at_ms")
        && !value.is_null()
        && !value
            .as_i64()
            .is_some_and(crate::team_events::valid_occurred_at_ms)
    {
        return Err(IntakeError::Invalid);
    }
    let queued: i64 =
        sqlx::query_scalar("SELECT count(*) FROM operation_intake WHERE state = 'queued'")
            .fetch_one(&mut *tx)
            .await?;
    let queued_by_installation: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM operation_intake WHERE state = 'queued' AND installation_id = $1",
    )
    .bind(request.installation_id)
    .fetch_one(&mut *tx)
    .await?;
    if queued >= 10_000 || queued_by_installation >= 500 {
        return Err(IntakeError::Overloaded);
    }
    sqlx::query("INSERT INTO operation_intake (position, operation_id, installation_id, contest_id, team_id, kind, request_hash, request_payload) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(position).bind(request.operation_id).bind(request.installation_id)
        .bind(contest_id).bind(request.team_id).bind(&request.kind)
        .bind(request_hash).bind(&request.payload).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(IntakeReceipt {
        operation_id: request.operation_id,
        state: "queued".into(),
        result: None,
    })
}

/// Each operation commits separately. If sending the response fails after a
/// partial batch, the client can safely retry every original ID and payload.
pub async fn enqueue_batch(
    pool: &PgPool,
    contest_id: Uuid,
    operations: &[IntakeRequest],
) -> Result<IntakeBatchReceipt, IntakeError> {
    if operations.is_empty() || operations.len() > 10 {
        return Err(IntakeError::Invalid);
    }
    let mut results = Vec::with_capacity(operations.len());
    for operation in operations {
        let item = match enqueue(pool, contest_id, operation).await {
            Ok(receipt) => IntakeBatchItem {
                operation_id: receipt.operation_id,
                state: receipt.state,
                result: receipt.result,
                reason: None,
            },
            Err(IntakeError::Invalid) => IntakeBatchItem {
                operation_id: operation.operation_id,
                state: "rejected".into(),
                result: None,
                reason: Some("invalid_operation".into()),
            },
            Err(IntakeError::Reused) => IntakeBatchItem {
                operation_id: operation.operation_id,
                state: "rejected".into(),
                result: None,
                reason: Some("operation_id_reused".into()),
            },
            Err(IntakeError::Overloaded) => IntakeBatchItem {
                operation_id: operation.operation_id,
                state: "retry".into(),
                result: None,
                reason: Some("overloaded".into()),
            },
            Err(error) => return Err(error),
        };
        results.push(item);
    }
    Ok(IntakeBatchReceipt { results })
}

pub async fn status(
    pool: &PgPool,
    installation_id: Uuid,
    operation_id: Uuid,
) -> Result<Option<IntakeReceipt>, IntakeError> {
    let row = sqlx::query("SELECT operation_id, state, response_payload FROM operation_intake WHERE operation_id = $1 AND installation_id = $2")
        .bind(operation_id).bind(installation_id).fetch_optional(pool).await?;
    row.as_ref().map(read_receipt).transpose()
}

/// Only an actual queue execution can finalize this receipt inside the
/// registration transaction. A direct request with the same ID is independent.
pub(crate) async fn finish_accepted(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    position: i64,
    operation_id: Uuid,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE operation_intake q SET state = 'accepted', response_payload = c.response_payload, processed_at = now()
         FROM client_operations c
         WHERE q.position = $1 AND q.state = 'queued' AND q.operation_id = $2
           AND c.operation_id = q.operation_id AND c.outcome = 'accepted'
           AND (c.installation_id, c.contest_id, c.team_id) = (q.installation_id, q.contest_id, q.team_id)
         RETURNING q.position"
    )
    .bind(position)
    .bind(operation_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

async fn process_locked(pool: &PgPool) -> Result<bool, String> {
    let row = sqlx::query("SELECT q.position, q.operation_id, q.contest_id, q.team_id, q.kind, q.request_payload FROM operation_intake q WHERE q.state = 'queued' AND q.next_attempt_at <= now() AND NOT EXISTS (SELECT 1 FROM sync_conflicts c WHERE c.team_id = q.team_id AND c.resolved_at IS NULL) ORDER BY q.position LIMIT 1")
        .fetch_optional(pool).await.map_err(|error| error.to_string())?;
    let Some(row) = row else {
        return Ok(false);
    };
    let position: i64 = row.get("position");
    let contest_id: Uuid = row.get("contest_id");
    let team_id: Uuid = row.get("team_id");
    let kind: String = row.get("kind");
    let payload: serde_json::Value = row.get("request_payload");
    let snapshot = |field: &str| {
        payload
            .get(field)
            .cloned()
            .map(serde_json::from_value::<RegistrationSnapshot>)
            .transpose()
            .map_err(|e| e.to_string())
    };
    let submission = registration::Submission {
        before: snapshot("before_snapshot")?,
        after: snapshot("after_snapshot")?,
        // Legacy queued requests could include arbitrary extra fields.
        occurred_at_ms: payload
            .get("occurred_at_ms")
            .and_then(serde_json::Value::as_i64)
            .filter(|ms| crate::team_events::valid_occurred_at_ms(*ms)),
        intake_position: Some(position),
    };
    let result = match kind.as_str() {
        "registration.confirm" => {
            let request: ConfirmRegistration =
                serde_json::from_value(payload).map_err(|error| error.to_string())?;
            registration::confirm_submission(pool, contest_id, team_id, &request, true, submission)
                .await
        }
        _ => {
            let request: UpdateRegistration =
                serde_json::from_value(payload).map_err(|error| error.to_string())?;
            let update_kind = match kind.as_str() {
                "registration.edit" => UpdateKind::Edit,
                "materials.update" => UpdateKind::SetMaterials,
                "registration.comment" => UpdateKind::EditComment,
                _ => return Err("unsupported queued operation kind".into()),
            };
            registration_update::update_submission(
                pool,
                contest_id,
                team_id,
                update_kind,
                &request,
                true,
                submission,
            )
            .await
        }
    };
    match result {
        Ok(result) => {
            // Newly accepted writes already finalized in the same transaction.
            // Recover an older interrupted worker or finish a non-acceptance.
            sqlx::query("UPDATE operation_intake SET state = $2, response_payload = $3, processed_at = now() WHERE position = $1 AND state = 'queued'")
                .bind(position).bind(&result.outcome)
                .bind(serde_json::to_value(&result).map_err(|error| error.to_string())?)
                .execute(pool).await.map_err(|error| error.to_string())?;
            Ok(true)
        }
        Err(error) => {
            sqlx::query("UPDATE operation_intake SET attempts = attempts + 1, next_attempt_at = now() + interval '5 seconds' WHERE position = $1 AND state = 'queued'")
                .bind(position).execute(pool).await.map_err(|db_error| db_error.to_string())?;
            Err(error)
        }
    }
}

/// One session-level advisory lock serializes consumers across backend processes.
pub async fn process_one(pool: &PgPool) -> Result<bool, String> {
    let mut connection = pool.acquire().await.map_err(|error| error.to_string())?;
    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock(88440503)")
        .fetch_one(&mut *connection)
        .await
        .map_err(|error| error.to_string())?;
    if !acquired {
        return Ok(false);
    }
    let result = process_locked(pool).await;
    let unlocked: Result<bool, _> = sqlx::query_scalar("SELECT pg_advisory_unlock(88440503)")
        .fetch_one(&mut *connection)
        .await;
    if unlocked.is_err() {
        return Err("could not release intake worker lock".into());
    }
    result
}

pub async fn run_worker(pool: PgPool) {
    loop {
        match process_one(&pool).await {
            Ok(true) => continue,
            Ok(false) => tokio::time::sleep(Duration::from_secs(2)).await,
            Err(_) => {
                crate::ops_logging::event("error", "operation_intake", "processing_failed");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}
