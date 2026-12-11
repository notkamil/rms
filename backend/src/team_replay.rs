//! Rebuild team state in memory. The journal is the only input, so callers
//! can verify a backup without access to live registrations or delivery queues.
use std::collections::BTreeMap;

use futures_util::TryStreamExt;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::registration_snapshot::RegistrationSnapshot;

#[derive(Debug, Default)]
pub struct TeamProjection {
    pub sequence: i64,
    pub registration: Option<RegistrationSnapshot>,
    pub active_disqualification: Option<Decision>,
    pub latest_admission: Option<Decision>,
    pub has_violation: bool,
}

#[derive(Debug)]
pub struct Decision {
    pub id: Uuid,
    pub sequence: i64,
    pub actor_kind: String,
    pub actor_id: Uuid,
    pub occurred_at_ms: i64,
    pub payload: Value,
}

// Both replay and the card fold the same ordered journal into effective decisions.
pub(crate) fn apply_decision<T>(
    ban: &mut Option<T>,
    admission: &mut Option<T>,
    has_violation: &mut bool,
    kind: &str,
    late: bool,
    violation: bool,
    entry: impl FnOnce() -> T,
) {
    match kind {
        "admission.marked" if !late => {
            *admission = Some(entry());
            *has_violation |= violation;
        }
        "admission.cancelled" => {
            *admission = None;
            *has_violation = false;
        }
        "disqualification.applied" => {
            *ban = Some(entry());
            *has_violation = false;
        }
        "disqualification.lifted" => {
            *ban = None;
            *has_violation = false;
        }
        _ => {}
    }
}

#[derive(sqlx::FromRow)]
struct Event {
    id: Uuid,
    actor_kind: String,
    actor_id: Option<Uuid>,
    occurred_at_ms: i64,
    contest_id: Uuid,
    team_id: Uuid,
    sequence: i64,
    kind: String,
    format_version: i16,
    payload: Value,
}

#[derive(serde::Deserialize)]
struct RegistrationPayload {
    snapshot: RegistrationSnapshot,
}

impl TeamProjection {
    fn apply(&mut self, event: Event) -> Result<(), String> {
        if self.sequence.checked_add(1) != Some(event.sequence) {
            return Err("non-contiguous team event sequence".into());
        }
        match (event.kind.as_str(), event.format_version) {
            ("registration.initial" | "registration.confirmed" | "registration.changed", 1) => {
                let RegistrationPayload { snapshot } = serde_json::from_value(event.payload)
                    .map_err(|error| format!("invalid registration snapshot: {error}"))?;
                if snapshot.team_id != event.team_id || snapshot.contest_id != event.contest_id {
                    return Err("registration belongs to a different team or contest".into());
                }
                if snapshot
                    .slots
                    .iter()
                    .any(|slot| slot.team_id != event.team_id)
                    || snapshot
                        .materials
                        .iter()
                        .any(|mark| mark.registration_id != snapshot.id)
                    || snapshot
                        .participant_changes
                        .iter()
                        .any(|change| change.registration_id != snapshot.id)
                {
                    return Err(
                        "registration contains mismatched roster or material references".into(),
                    );
                }
                let valid = match (&self.registration, event.kind.as_str()) {
                    (None, "registration.initial") => event.sequence == 1 && snapshot.version > 0,
                    (None, "registration.confirmed") => snapshot.version == 1,
                    (Some(previous), "registration.changed") => {
                        previous.id == snapshot.id
                            && previous.version.checked_add(1) == Some(snapshot.version)
                    }
                    _ => false,
                };
                if !valid {
                    return Err("inconsistent registration identity or version".into());
                }
                self.registration = Some(snapshot);
            }
            (
                "disqualification.applied"
                | "disqualification.lifted"
                | "admission.marked"
                | "admission.cancelled",
                1,
            ) => {
                if event.kind != "admission.marked"
                    && event.payload["reason"]
                        .as_str()
                        .is_none_or(|r| r.trim().is_empty())
                {
                    return Err("missing decision reason".into());
                }
                let actor_id = event.actor_id.ok_or("missing decision actor")?;
                let violation = !event.payload["disqualification_id"].is_null();
                if violation
                    && self.active_disqualification.as_ref().is_none_or(|ban| {
                        event.payload["disqualification_id"] != ban.id.to_string()
                    })
                {
                    return Err("incident references an inactive disqualification".into());
                }
                apply_decision(
                    &mut self.active_disqualification,
                    &mut self.latest_admission,
                    &mut self.has_violation,
                    &event.kind,
                    event.payload["late"] == true,
                    violation,
                    || Decision {
                        id: event.id,
                        sequence: event.sequence,
                        actor_kind: event.actor_kind,
                        actor_id,
                        occurred_at_ms: event.occurred_at_ms,
                        payload: event.payload,
                    },
                );
            }
            (kind, version) => return Err(format!("unsupported event {kind} v{version}")),
        }
        self.sequence = event.sequence;
        Ok(())
    }
}

/// Keys are (contest ID, team ID). Teams without events have no entry.
/// One statement gives a consistent snapshot and streams even a long history.
pub async fn replay(
    db: &mut PgConnection,
) -> Result<BTreeMap<(Uuid, Uuid), TeamProjection>, String> {
    let mut events = sqlx::query_as::<_, Event>(
        "SELECT id, contest_id, team_id, sequence, kind, format_version, payload,
                actor_kind, actor_id, floor(extract(epoch FROM occurred_at) * 1000)::bigint AS occurred_at_ms
         FROM team_events ORDER BY team_id, sequence",
    )
    .fetch(db);
    let mut projections = BTreeMap::<_, TeamProjection>::new();
    while let Some(event) = events.try_next().await.map_err(|e| e.to_string())? {
        let key = (event.contest_id, event.team_id);
        let sequence = event.sequence;
        projections
            .entry(key)
            .or_default()
            .apply(event)
            .map_err(|error| format!("team {} event {sequence}: {error}", key.1))?;
    }
    Ok(projections)
}
