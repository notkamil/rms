//! Team decisions share the operation ID namespace and team lock with registration.
//! Successful decisions, rejection receipts and sync notifications commit together.
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::post,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    installation_access,
    registration::RegistrationActor as Actor,
    team_events::{self, NewEvent},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Action {
    operation_id: Uuid,
    kind: String,
    observed_sequence: i64,
    #[serde(default)]
    confirmed: bool,
    #[serde(default)]
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    occurred_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    confirm_repeat: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    confirm_unregistered: bool,
    // Delivery can switch after an unknown result without changing identity.
    #[serde(default, skip_serializing)]
    offline_passage: bool,
}

type Reply = Result<(StatusCode, Json<Value>), StatusCode>;

pub(crate) fn admin_router() -> Router<AuthState> {
    Router::new().route(
        "/api/admin/contests/{contest_id}/teams/{team_id}/actions",
        post(admin_action),
    )
}

pub fn phone_router(pool: PgPool) -> Router {
    Router::new()
        .route(
            "/api/contests/{contest_id}/teams/{team_id}/actions",
            post(phone_action),
        )
        .with_state(pool)
}

async fn admin_action(
    State(state): State<AuthState>,
    Path((contest, team)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(action): Json<Action>,
) -> Reply {
    let session = admin_auth::authorize_mutation(&state, &headers).await?;
    execute(
        &state.pool,
        contest,
        team,
        Actor::Admin(session.admin.id),
        action,
    )
    .await
}

async fn phone_action(
    State(pool): State<PgPool>,
    headers: HeaderMap,
    Path((contest, team)): Path<(Uuid, Uuid)>,
    Json(action): Json<Action>,
) -> Reply {
    let installation = installation_access::authenticate(&pool, &headers).await?;
    if action.kind != "admission.mark" {
        return Err(StatusCode::FORBIDDEN);
    }
    execute(&pool, contest, team, Actor::Registrar(installation), action).await
}

fn reply(receipt: Value) -> Reply {
    let status = match receipt["reason"].as_str() {
        None => StatusCode::OK,
        Some("operation_id_reused" | "stale_team_state") => StatusCode::CONFLICT,
        Some("hall_admission_permission_required") => StatusCode::FORBIDDEN,
        Some(_) => StatusCode::UNPROCESSABLE_ENTITY,
    };
    Ok((status, Json(receipt)))
}

fn rejected(id: Uuid, reason: &str) -> Value {
    json!({"operation_id":id,"outcome":"rejected","reason":reason})
}

fn internal(_: impl std::fmt::Display) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

#[derive(sqlx::FromRow)]
struct PriorReceipt {
    request_hash: String,
    response_payload: Value,
    eligible: bool,
    offline_response: Option<Value>,
}

async fn execute(pool: &PgPool, contest: Uuid, team: Uuid, actor: Actor, action: Action) -> Reply {
    let event_kind = match action.kind.as_str() {
        "admission.mark" => "admission.marked",
        "admission.cancel" => "admission.cancelled",
        "disqualification.apply" => "disqualification.applied",
        "disqualification.lift" => "disqualification.lifted",
        _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
    };
    let id = action.operation_id;
    let fingerprint = json!([contest, team, actor.kind(), actor.id(), action]);
    let hash = format!("{:x}", Sha256::digest(fingerprint.to_string().as_bytes()));
    let mut tx = pool.begin().await.map_err(internal)?;
    // Intake checks client_operations while holding this clock exclusively.
    // Shared locks allow independent actions to proceed concurrently.
    sqlx::query("SELECT singleton FROM operation_intake_clock WHERE singleton FOR SHARE")
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    sqlx::query("SELECT id FROM teams WHERE id=$1 AND contest_id=$2 FOR UPDATE")
        .bind(team)
        .bind(contest)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let previous = sqlx::query_as::<_, PriorReceipt>(
        "SELECT c.request_hash, c.response_payload, o.response_payload AS offline_response,
                o.operation_id IS NOT NULL AS eligible
         FROM client_operations c
         LEFT JOIN admission_offline_receipts o USING (operation_id)
         WHERE c.operation_id=$1",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    let followup = previous.is_some();
    if let Some(previous) = previous {
        if previous.request_hash != hash {
            return reply(rejected(id, "operation_id_reused"));
        }
        if !action.offline_passage || !previous.eligible {
            return reply(previous.response_payload);
        }
        if let Some(receipt) = previous.offline_response {
            return reply(receipt);
        }
        // A physical passage was confirmed after the online decision. Check
        // current grants and team state exactly as for an initial offline mark.
    }
    let queued: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM operation_intake WHERE operation_id=$1)")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
    if queued {
        return reply(rejected(id, "operation_id_reused"));
    }
    let permitted = match actor {
        Actor::Admin(_) => true,
        Actor::Registrar(installation) => installation_access::has_contest_permission(
            &mut tx,
            installation,
            contest,
            installation_access::ContestPermission::HallAdmission,
        )
        .await
        .map_err(internal)?,
    };
    let state = load_state(&mut tx, team, action.observed_sequence)
        .await
        .map_err(internal)?;
    let decision = if permitted {
        state.decide(&action, actor)
    } else {
        Err("hall_admission_permission_required")
    };
    let (outcome, receipt) = match &decision {
        Ok(payload) => {
            let mut receipt =
                json!({"operation_id":id,"outcome":"accepted","sequence":state.last_sequence+1});
            if payload["late"] == true {
                receipt["late"] = json!(true);
            }
            ("accepted", receipt)
        }
        Err(reason) => {
            let mut receipt = rejected(id, reason);
            if *reason == "team_disqualified" && state.disqualification_id.is_some() {
                // A device may have synced partway from its submitted snapshot
                // to this decision while waiting for the response.
                receipt["sequence"] = json!(state.last_sequence);
                receipt["disqualification_reason"] = json!(state.ban_reason);
            }
            ("rejected", receipt)
        }
    };
    if followup {
        sqlx::query(
            "UPDATE admission_offline_receipts SET response_payload=$2, received_at=now()
             WHERE operation_id=$1 AND response_payload IS NULL RETURNING operation_id",
        )
        .bind(id)
        .bind(&receipt)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
    } else {
        let mut request_payload = json!(action);
        if action.kind == "admission.mark" {
            request_payload["offline_passage"] = json!(action.offline_passage);
        }
        let inserted = sqlx::query(
        "INSERT INTO client_operations (operation_id, installation_id, actor_admin_id, contest_id,
            team_id, kind, request_hash, request_payload, outcome, response_payload)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT (operation_id) DO NOTHING",
    )
    .bind(id)
    .bind(actor.installation_id())
    .bind(actor.admin_id())
    .bind(contest)
    .bind(team)
    .bind(&action.kind)
    .bind(hash)
    .bind(request_payload)
    .bind(outcome)
    .bind(&receipt)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
        // Identical submissions are serialized by the same team row. A race on
        // another team can only be a different operation reusing this ID.
        if inserted.rows_affected() == 0 {
            return reply(rejected(id, "operation_id_reused"));
        }

        if actor.installation_id().is_some()
            && action.kind == "admission.mark"
            && !action.offline_passage
            && state.allows_followup(&action, &decision)
        {
            sqlx::query("INSERT INTO admission_offline_receipts (operation_id) VALUES ($1)")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(internal)?;
        }
    }
    if let Ok(payload) = decision {
        team_events::append(
            &mut tx,
            NewEvent {
                contest_id: contest,
                team_id: team,
                operation_id: id,
                actor_kind: actor.kind(),
                actor_id: actor.id(),
                kind: event_kind,
                occurred_at_ms: action.occurred_at_ms,
                payload,
            },
        )
        .await
        .map_err(internal)?;
    }
    // The original sync entry and service history stay attached to the online
    // rejection. Only a newly recorded fact needs another sync notification.
    if !followup || outcome == "accepted" {
        notify(&mut tx, id, followup, outcome)
            .await
            .map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    reply(receipt)
}

async fn notify(
    tx: &mut Transaction<'_, Postgres>,
    operation: Uuid,
    followup: bool,
    outcome: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH tick AS (
        UPDATE change_feed_clock SET position=position+1 WHERE singleton RETURNING position
    ) INSERT INTO change_events (position,contest_id,team_id,operation_id,outcome,event_kind)
      SELECT position,contest_id,team_id,CASE WHEN NOT $2 THEN operation_id END,$3,kind
      FROM tick CROSS JOIN client_operations WHERE operation_id=$1",
    )
    .bind(operation)
    .bind(followup)
    .bind(outcome)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct ActionState {
    last_sequence: i64,
    cancellation_sequence: i64,
    admission_id: Option<Uuid>,
    disqualification_id: Option<Uuid>,
    ban_reason: Option<String>,
    enabled: bool,
    registered: bool,
    saw_admission: bool,
    saw_ban: bool,
}

// Reconstruct the two warnings in the caller's snapshot. In particular, another
// phone can have marked a passage since that snapshot, without a known repeat.
async fn load_state(
    tx: &mut Transaction<'_, Postgres>,
    team: Uuid,
    observed: i64,
) -> Result<ActionState, sqlx::Error> {
    sqlx::query_as(
        "SELECT s.last_sequence, s.cancellation_sequence, s.admission_id, s.disqualification_id, ban.payload->>'reason' AS ban_reason,
                c.hall_admission_enabled AS enabled,
                EXISTS(SELECT 1 FROM registrations WHERE team_id=$1) AS registered,
                COALESCE((SELECT kind='admission.marked' FROM team_events
                     WHERE team_id=$1 AND sequence <= $2 AND kind IN ('admission.marked','admission.cancelled')
                       AND payload->>'late' IS DISTINCT FROM 'true' ORDER BY sequence DESC LIMIT 1),false) AS saw_admission,
                COALESCE((SELECT kind='disqualification.applied' FROM team_events
                     WHERE team_id=$1 AND sequence <= $2 AND kind IN ('disqualification.applied','disqualification.lifted')
                     ORDER BY sequence DESC LIMIT 1),false) AS saw_ban
         FROM team_action_state s JOIN contests c ON c.id=s.contest_id
         LEFT JOIN team_events ban ON ban.id=s.disqualification_id
         WHERE s.team_id=$1"
    ).bind(team).bind(observed).fetch_one(&mut **tx).await
}

impl ActionState {
    fn allows_followup(&self, action: &Action, decision: &Result<Value, &str>) -> bool {
        match decision {
            Err("team_disqualified") => !self.saw_ban && self.disqualification_id.is_some(),
            // A future or negative sequence is also stale, but is never an
            // admission that predates a cancellation.
            Err("stale_team_state") => {
                (0..self.cancellation_sequence).contains(&action.observed_sequence)
            }
            _ => false,
        }
    }

    fn decide(&self, action: &Action, actor: Actor) -> Result<Value, &'static str> {
        if !(0..=self.last_sequence).contains(&action.observed_sequence) {
            return Err("stale_team_state");
        }
        if action
            .occurred_at_ms
            .is_some_and(|ms| !team_events::valid_occurred_at_ms(ms))
            || (actor.admin_id().is_some()
                && (action.occurred_at_ms.is_some() || action.offline_passage))
        {
            return Err("invalid_action_metadata");
        }
        if action.kind == "admission.mark" {
            return self.admit(action);
        }
        let reason = action.reason.trim();
        if !action.confirmed || reason.is_empty() {
            return Err("confirmation_and_reason_required");
        }
        let applicable = match action.kind.as_str() {
            "admission.cancel" => self.enabled && self.admission_id.is_some(),
            "disqualification.lift" => self.disqualification_id.is_some(),
            "disqualification.apply" => self.disqualification_id.is_none(),
            _ => false,
        };
        if action.observed_sequence != self.last_sequence || !applicable {
            return Err("stale_team_state");
        }
        Ok(json!({"reason":reason}))
    }

    fn admit(&self, action: &Action) -> Result<Value, &'static str> {
        if !self.enabled {
            return Err("hall_admission_disabled");
        }
        if self.saw_ban || (self.disqualification_id.is_some() && !action.offline_passage) {
            return Err("team_disqualified");
        }
        let late = action.observed_sequence < self.cancellation_sequence;
        if late && !action.offline_passage {
            return Err("stale_team_state");
        }
        if !self.registered && !action.confirm_unregistered {
            return Err("confirm_unregistered_required");
        }
        if self.saw_admission && !action.confirm_repeat {
            return Err("confirm_repeat_required");
        }
        let mut warnings = Vec::new();
        if action.confirm_unregistered {
            warnings.push("unregistered");
        }
        if action.confirm_repeat {
            warnings.push("repeat");
        }
        if late {
            warnings.push("late");
        } else if self.disqualification_id.is_some() {
            warnings.push("disqualified_offline");
        }
        Ok(json!({
            "observed_sequence":action.observed_sequence, "offline_passage":action.offline_passage,
            "warnings":warnings, "confirm_unregistered":action.confirm_unregistered,
            "confirm_repeat":action.confirm_repeat, "late":late,
            "disqualification_id":self.disqualification_id,
        }))
    }
}
