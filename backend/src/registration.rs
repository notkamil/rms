use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::registration_conflicts::{self, RegistrationSnapshot};
use crate::registration_domain::{
    ParticipantChangeInput, registration_comment, registration_status, validate_changes,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ConfirmRegistration {
    pub operation_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<Uuid>,
    pub source_revision: i64,
    pub base_version: i64,
    pub organizer_comment_ack: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub participant_changes: Vec<ParticipantChangeInput>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub free_comment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub received_materials: Vec<String>,
}

/// Transport metadata stays separate from the legacy typed command and its hash.
/// Only the intake worker supplies a queue position.
#[derive(Default)]
pub(crate) struct Submission {
    pub before: Option<RegistrationSnapshot>,
    pub after: Option<RegistrationSnapshot>,
    pub occurred_at_ms: Option<i64>,
    pub intake_position: Option<i64>,
}

#[derive(Clone, Copy)]
pub(crate) enum RegistrationActor {
    Registrar(Uuid),
    Admin(Uuid),
}

impl RegistrationActor {
    pub(crate) fn id(self) -> Uuid {
        match self {
            Self::Registrar(id) | Self::Admin(id) => id,
        }
    }

    pub(crate) fn kind(self) -> &'static str {
        match self {
            Self::Registrar(_) => "registrar",
            Self::Admin(_) => "admin",
        }
    }

    pub(crate) fn installation_id(self) -> Option<Uuid> {
        match self {
            Self::Registrar(id) => Some(id),
            Self::Admin(_) => None,
        }
    }

    pub(crate) fn admin_id(self) -> Option<Uuid> {
        match self {
            Self::Registrar(_) => None,
            Self::Admin(id) => Some(id),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RegistrationResult {
    pub operation_id: Uuid,
    pub outcome: String,
    pub registration_id: Option<Uuid>,
    pub version: Option<i64>,
    pub status: Option<String>,
    #[serde(default)]
    pub current_source_revision: Option<i64>,
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict_id: Option<Uuid>,
}

fn result(operation_id: Uuid, outcome: &str, reason: Option<&str>) -> RegistrationResult {
    RegistrationResult {
        operation_id,
        outcome: outcome.into(),
        registration_id: None,
        version: None,
        status: None,
        current_source_revision: None,
        reason: reason.map(str::to_owned),
        conflict_id: None,
    }
}

fn request_hash(request: &ConfirmRegistration, contest_id: Uuid, team_id: Uuid) -> String {
    let payload = serde_json::json!({
        "contest_id": contest_id,
        "team_id": team_id,
        "request": request,
    });
    format!("{:x}", Sha256::digest(payload.to_string().as_bytes()))
}

pub async fn confirm(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &ConfirmRegistration,
) -> Result<RegistrationResult, String> {
    confirm_with_access(pool, contest_id, team_id, request, false).await
}

pub async fn confirm_with_access(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &ConfirmRegistration,
    require_grant: bool,
) -> Result<RegistrationResult, String> {
    confirm_with_snapshots(
        pool,
        contest_id,
        team_id,
        request,
        require_grant,
        None,
        None,
    )
    .await
}

pub async fn confirm_with_snapshots(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &ConfirmRegistration,
    require_grant: bool,
    submitted_before: Option<RegistrationSnapshot>,
    submitted_after: Option<RegistrationSnapshot>,
) -> Result<RegistrationResult, String> {
    confirm_submission(
        pool,
        contest_id,
        team_id,
        request,
        require_grant,
        Submission {
            before: submitted_before,
            after: submitted_after,
            ..Default::default()
        },
    )
    .await
}

pub(crate) async fn confirm_submission(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &ConfirmRegistration,
    require_grant: bool,
    submission: Submission,
) -> Result<RegistrationResult, String> {
    let actor =
        RegistrationActor::Registrar(request.installation_id.ok_or("installation_id_required")?);
    confirm_internal(
        pool,
        contest_id,
        team_id,
        request,
        require_grant,
        submission,
        actor,
    )
    .await
}

pub async fn confirm_as_admin(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &ConfirmRegistration,
    admin_id: Uuid,
    before: RegistrationSnapshot,
    after: RegistrationSnapshot,
) -> Result<RegistrationResult, String> {
    if request.installation_id.is_some() {
        return Err("admin_operation_has_installation_id".into());
    }
    confirm_internal(
        pool,
        contest_id,
        team_id,
        request,
        false,
        Submission {
            before: Some(before),
            after: Some(after),
            ..Default::default()
        },
        RegistrationActor::Admin(admin_id),
    )
    .await
}

async fn confirm_internal(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &ConfirmRegistration,
    require_grant: bool,
    submission: Submission,
    actor: RegistrationActor,
) -> Result<RegistrationResult, String> {
    let Submission {
        before: submitted_before,
        after: submitted_after,
        occurred_at_ms,
        intake_position,
    } = submission;
    let admin_payload = matches!(actor, RegistrationActor::Admin(_)).then(|| {
        serde_json::json!({"command": request, "before_snapshot": submitted_before, "after_snapshot": submitted_after})
    });
    let hash = if submitted_before.is_none() && submitted_after.is_none() {
        request_hash(request, contest_id, team_id)
    } else {
        let mut payload = serde_json::json!({
            "contest_id":contest_id,"team_id":team_id,"request":request,
            "before_snapshot":&submitted_before,"after_snapshot":&submitted_after
        });
        if matches!(actor, RegistrationActor::Admin(_)) {
            payload["actor_admin_id"] = serde_json::json!(actor.id());
        }
        format!("{:x}", Sha256::digest(payload.to_string().as_bytes()))
    };
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let team = sqlx::query(
        "SELECT number, organizer_comment, source_revision FROM teams \
         WHERE id = $1 AND contest_id = $2 FOR UPDATE",
    )
    .bind(team_id)
    .bind(contest_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let Some(team) = team else {
        return Ok(result(
            request.operation_id,
            "rejected",
            Some("team_not_found"),
        ));
    };

    if let Some(existing) = sqlx::query(
        "SELECT request_hash, response_payload FROM client_operations WHERE operation_id = $1",
    )
    .bind(request.operation_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    {
        let saved_hash: String = existing.get("request_hash");
        if saved_hash != hash {
            return Ok(result(
                request.operation_id,
                "rejected",
                Some("operation_id_reused"),
            ));
        }
        let saved: serde_json::Value = existing.get("response_payload");
        return serde_json::from_value(saved).map_err(|e| e.to_string());
    }

    if require_grant
        && !crate::installation_access::has_contest_permission(
            &mut tx,
            actor.installation_id().ok_or("registrar_required")?,
            contest_id,
            crate::installation_access::ContestPermission::Registration,
        )
        .await?
    {
        let response = crate::installation_access::record_permission_denied(
            &mut tx,
            crate::installation_access::DeniedOperation {
                contest_id,
                team_id,
                installation_id: actor.installation_id().ok_or("registrar_required")?,
                operation_id: request.operation_id,
                kind: "registration.confirm",
                hash: &hash,
                payload: serde_json::to_value(request).map_err(|e| e.to_string())?,
            },
        )
        .await?;
        crate::change_feed::append(&mut tx, contest_id, team_id, &response).await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        return Ok(response);
    }

    let existing_registration =
        sqlx::query("SELECT r.id, r.version, r.free_comment, \
                    EXISTS(SELECT 1 FROM participant_changes c WHERE c.registration_id = r.id AND c.active) AS has_changes \
                    FROM registrations r WHERE r.team_id = $1")
            .bind(team_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    let organizer_comment: String = team.get("organizer_comment");
    let source_revision: i64 = team.get("source_revision");
    let number: String = team.get("number");
    let mut slots: [Option<String>; 3] = [None, None, None];
    for row in sqlx::query("SELECT slot_no, original_name FROM team_slots WHERE team_id = $1")
        .bind(team_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
    {
        let slot_no: i16 = row.get("slot_no");
        slots[(slot_no - 1) as usize] = row.get("original_name");
    }
    let validated_changes = validate_changes(&slots, &request.participant_changes);
    let material_rows =
        sqlx::query("SELECT id, key FROM material_types WHERE contest_id = $1 AND is_enabled")
            .bind(contest_id)
            .fetch_all(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    let mut material_ids = Vec::new();
    let mut seen_materials = std::collections::HashSet::new();
    let mut invalid_material = false;
    for key in &request.received_materials {
        let found = material_rows
            .iter()
            .find(|row| row.get::<String, _>("key") == *key);
        if !seen_materials.insert(key) || found.is_none() {
            invalid_material = true;
            break;
        }
        material_ids.push(found.expect("checked").get::<Uuid, _>("id"));
    }
    let unresolved = registration_conflicts::open_for_team(&mut tx, team_id).await?;
    let mut response = if unresolved.is_some() {
        result(
            request.operation_id,
            "rejected",
            Some("team_conflict_unresolved"),
        )
    } else if let Some(existing) = existing_registration {
        RegistrationResult {
            operation_id: request.operation_id,
            outcome: "conflict".into(),
            registration_id: Some(existing.get("id")),
            version: Some(existing.get("version")),
            status: Some(
                if existing.get::<bool, _>("has_changes")
                    || !existing.get::<String, _>("free_comment").trim().is_empty()
                {
                    "REG WITH COMM"
                } else {
                    "REGISTRED"
                }
                .into(),
            ),
            current_source_revision: Some(source_revision),
            reason: Some("already_registered".into()),
            conflict_id: None,
        }
    } else if sqlx::query_scalar::<_, bool>(
        "SELECT disqualification_id IS NOT NULL FROM team_action_state WHERE team_id = $1",
    )
    .bind(team_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    {
        result(request.operation_id, "rejected", Some("team_disqualified"))
    } else if request.base_version != 0 {
        let mut conflict = result(
            request.operation_id,
            "conflict",
            Some("base_version_mismatch"),
        );
        conflict.current_source_revision = Some(source_revision);
        conflict
    } else if request.source_revision != source_revision {
        let mut conflict = result(
            request.operation_id,
            "conflict",
            Some("source_revision_changed"),
        );
        conflict.current_source_revision = Some(source_revision);
        conflict
    } else if !organizer_comment.trim().is_empty() && !request.organizer_comment_ack {
        result(
            request.operation_id,
            "rejected",
            Some("organizer_comment_ack_required"),
        )
    } else if invalid_material {
        result(
            request.operation_id,
            "rejected",
            Some("invalid_material_type"),
        )
    } else if let Err(reason) = &validated_changes {
        result(request.operation_id, "rejected", Some(*reason))
    } else {
        RegistrationResult {
            operation_id: request.operation_id,
            outcome: "accepted".into(),
            registration_id: Some(Uuid::new_v4()),
            version: Some(1),
            status: Some(
                registration_status(
                    validated_changes.as_ref().expect("validated"),
                    &request.free_comment,
                )
                .into(),
            ),
            current_source_revision: Some(source_revision),
            reason: None,
            conflict_id: None,
        }
    };
    let mut conflict_states = None;
    if matches!(response.outcome.as_str(), "accepted" | "conflict") {
        let current =
            registration_conflicts::current_snapshot(&mut tx, team_id, source_revision).await?;
        let base = match submitted_before {
            Some(snapshot) => {
                match registration_conflicts::normalized_snapshot(&mut tx, team_id, snapshot).await
                {
                    Ok(value) => value,
                    Err(_) => {
                        response = result(
                            request.operation_id,
                            "rejected",
                            Some("invalid_before_snapshot"),
                        );
                        RegistrationSnapshot::empty(source_revision)
                    }
                }
            }
            None => RegistrationSnapshot::empty(source_revision),
        };
        let proposed = RegistrationSnapshot {
            version: 1,
            source_revision: request.source_revision,
            participant_changes: validated_changes
                .as_ref()
                .ok()
                .map(|changes| {
                    changes
                        .iter()
                        .cloned()
                        .map(registration_conflicts::recorded_as_input)
                        .collect()
                })
                .unwrap_or_default(),
            free_comment: request.free_comment.trim().to_owned(),
            received_materials: request.received_materials.clone(),
        };
        let mut proposed = proposed;
        proposed.normalize();
        if response.outcome == "accepted" && base != current {
            response = result(
                request.operation_id,
                "rejected",
                Some("invalid_before_snapshot"),
            );
        }
        if let Some(after) = submitted_after {
            match registration_conflicts::normalized_snapshot(&mut tx, team_id, after).await {
                Ok(after) if after == proposed => {}
                _ => {
                    response = result(
                        request.operation_id,
                        "rejected",
                        Some("invalid_after_snapshot"),
                    )
                }
            }
        }
        if response.outcome == "conflict"
            && current.version > 0
            && actor.installation_id().is_some()
        {
            let id = Uuid::new_v4();
            response.conflict_id = Some(id);
            conflict_states = Some((id, base, current, proposed));
        }
    }
    let payload = match admin_payload {
        Some(payload) => payload,
        None => serde_json::to_value(request).map_err(|e| e.to_string())?,
    };
    let response_payload = serde_json::to_value(&response).map_err(|e| e.to_string())?;
    let inserted = sqlx::query(
        "INSERT INTO client_operations \
         (operation_id, installation_id, actor_admin_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) \
         VALUES ($1, $2, $3, $4, $5, 'registration.confirm', $6, $7, $8, $9) \
         ON CONFLICT (operation_id) DO NOTHING RETURNING operation_id",
    )
    .bind(request.operation_id)
    .bind(actor.installation_id())
    .bind(actor.admin_id())
    .bind(contest_id)
    .bind(team_id)
    .bind(&hash)
    .bind(payload)
    .bind(&response.outcome)
    .bind(response_payload)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if inserted.is_none() {
        let existing = sqlx::query(
            "SELECT request_hash, response_payload FROM client_operations WHERE operation_id = $1",
        )
        .bind(request.operation_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        if existing.get::<String, _>("request_hash") != hash {
            return Ok(result(
                request.operation_id,
                "rejected",
                Some("operation_id_reused"),
            ));
        }
        return serde_json::from_value(existing.get("response_payload")).map_err(|e| e.to_string());
    }
    if let Some((id, base, current, proposed)) = conflict_states {
        registration_conflicts::record(
            &mut tx,
            contest_id,
            team_id,
            id,
            request.operation_id,
            actor.installation_id().ok_or("registrar_required")?,
            &base,
            &current,
            &proposed,
        )
        .await?;
    }

    if response.outcome == "accepted" {
        let changes = validated_changes.expect("accepted registration has valid changes");
        let registration_id = response
            .registration_id
            .expect("accepted registration has ID");
        let ack_hash = (!organizer_comment.trim().is_empty())
            .then(|| format!("{:x}", Sha256::digest(organizer_comment.as_bytes())));
        sqlx::query(
            "INSERT INTO registrations \
             (id, team_id, source_revision_at_registration, organizer_comment_ack_hash, \
              organizer_comment_ack_at, free_comment, created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id) \
             VALUES ($1, $2, $3, $4, CASE WHEN $4::text IS NULL THEN NULL ELSE now() END, \
                     $5, $6, $7, $6, $7)",
        )
        .bind(registration_id)
        .bind(team_id)
        .bind(source_revision)
        .bind(ack_hash)
        .bind(request.free_comment.trim())
        .bind(actor.kind())
        .bind(actor.id())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        for change in &changes {
            let change_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO participant_changes \
                 (id, registration_id, slot_no, kind, original_name_snapshot, absence_reason_text, \
                  replacement_reason_text, replacement_name, replacement_surname) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(change_id)
            .bind(registration_id)
            .bind(change.slot_no)
            .bind(change.kind.as_db())
            .bind(&change.original_name_snapshot)
            .bind(&change.absence_reason_text)
            .bind(&change.replacement_reason_text)
            .bind(&change.replacement_name)
            .bind(&change.replacement_surname)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            crate::replacement_badges::create_as(
                &mut tx,
                contest_id,
                team_id,
                change_id,
                change,
                actor.kind(),
                actor.id(),
            )
            .await?;
        }
        for material_type_id in &material_ids {
            sqlx::query("INSERT INTO registration_materials (registration_id, material_type_id, received, updated_by, updated_by_admin_id) VALUES ($1, $2, TRUE, $3, $4)")
                .bind(registration_id)
                .bind(material_type_id)
                .bind(actor.installation_id())
                .bind(actor.admin_id())
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;
        }
        let status = registration_status(&changes, &request.free_comment);
        let comment = registration_comment(&changes, &request.free_comment);
        sqlx::query(
            "INSERT INTO registration_audit \
             (id, registration_id, operation_id, actor_installation_id, actor_admin_id, action, after_state) \
             VALUES ($1, $2, $3, $4, $5, 'registration.confirm', $6)",
        )
        .bind(Uuid::new_v4())
        .bind(registration_id)
        .bind(request.operation_id)
        .bind(actor.installation_id())
        .bind(actor.admin_id())
        .bind(serde_json::json!({
            "number": number,
            "status": status,
            "comment": comment,
            "free_comment": request.free_comment.trim(),
            "participant_changes": changes,
            "received_materials": request.received_materials,
            "version": 1
        }))
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        sqlx::query(
            "INSERT INTO sheets_outbox (id, contest_id, team_id, desired_version) \
             VALUES ($1, $2, $3, 1)",
        )
        .bind(Uuid::new_v4())
        .bind(contest_id)
        .bind(team_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        crate::team_events::append_registration(
            &mut tx,
            request.operation_id,
            occurred_at_ms,
            intake_position,
        )
        .await?;
    }
    crate::change_feed::append(&mut tx, contest_id, team_id, &response).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_new_fields_preserve_the_first_registration_receipt_payload() {
        let request = ConfirmRegistration {
            operation_id: Uuid::new_v4(),
            installation_id: Some(Uuid::new_v4()),
            source_revision: 1,
            base_version: 0,
            organizer_comment_ack: true,
            participant_changes: vec![],
            free_comment: String::new(),
            received_materials: vec![],
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            serde_json::json!({
                "operation_id": request.operation_id,
                "installation_id": request.installation_id,
                "source_revision": 1,
                "base_version": 0,
                "organizer_comment_ack": true
            })
        );
    }
}
