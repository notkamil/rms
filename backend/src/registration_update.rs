use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::{
    registration::{RegistrationActor, RegistrationResult, Submission},
    registration_conflicts::{self, RegistrationSnapshot, ResolutionRequest},
    registration_domain::{
        ChangeKind, ParticipantChangeInput, RecordedChange, registration_comment,
        registration_status, validate_changes,
    },
};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct UpdateRegistration {
    pub operation_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<Uuid>,
    pub base_version: i64,
    #[serde(default)]
    pub source_revision: Option<i64>,
    #[serde(default)]
    pub participant_changes: Vec<ParticipantChangeInput>,
    #[serde(default)]
    pub free_comment: String,
    #[serde(default)]
    pub received_materials: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UpdateKind {
    Edit,
    ReceiveMaterials,
    SetMaterials,
    EditComment,
    Resolve,
}

impl UpdateKind {
    fn as_db(self) -> &'static str {
        match self {
            Self::Edit => "registration.edit",
            Self::ReceiveMaterials => "materials.receive",
            Self::SetMaterials => "materials.update",
            Self::EditComment => "comment.update",
            Self::Resolve => "conflict.resolve",
        }
    }

    fn full_edit(self) -> bool {
        matches!(self, Self::Edit | Self::Resolve)
    }

    fn changes_comment(self) -> bool {
        matches!(self, Self::Edit | Self::EditComment | Self::Resolve)
    }
}

#[derive(Clone, Copy)]
struct ResolutionContext {
    conflict_id: Uuid,
    actor_kind: &'static str,
    actor_id: Uuid,
}

fn response(
    request: &UpdateRegistration,
    outcome: &str,
    reason: Option<&str>,
) -> RegistrationResult {
    RegistrationResult {
        operation_id: request.operation_id,
        outcome: outcome.into(),
        registration_id: None,
        version: None,
        status: None,
        current_source_revision: None,
        reason: reason.map(str::to_owned),
        conflict_id: None,
    }
}

fn read_change(row: &sqlx::postgres::PgRow) -> Result<(Uuid, RecordedChange), String> {
    let kind: String = row.get("kind");
    Ok((
        row.get("id"),
        RecordedChange {
            slot_no: row.get("slot_no"),
            kind: ChangeKind::from_db(&kind)?,
            original_name_snapshot: row.get("original_name_snapshot"),
            absence_reason_text: row.get("absence_reason_text"),
            replacement_reason_text: row.get("replacement_reason_text"),
            replacement_name: row.get("replacement_name"),
            replacement_surname: row.get("replacement_surname"),
        },
    ))
}

pub async fn update(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    kind: UpdateKind,
    request: &UpdateRegistration,
) -> Result<RegistrationResult, String> {
    update_with_access(pool, contest_id, team_id, kind, request, false).await
}

pub async fn update_with_access(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    kind: UpdateKind,
    request: &UpdateRegistration,
    require_grant: bool,
) -> Result<RegistrationResult, String> {
    update_submission(
        pool,
        contest_id,
        team_id,
        kind,
        request,
        require_grant,
        Submission::default(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn update_with_snapshots(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    kind: UpdateKind,
    request: &UpdateRegistration,
    require_grant: bool,
    before: Option<RegistrationSnapshot>,
    after: Option<RegistrationSnapshot>,
) -> Result<RegistrationResult, String> {
    update_submission(
        pool,
        contest_id,
        team_id,
        kind,
        request,
        require_grant,
        Submission {
            before,
            after,
            ..Default::default()
        },
    )
    .await
}

pub(crate) async fn update_submission(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    kind: UpdateKind,
    request: &UpdateRegistration,
    require_grant: bool,
    submission: Submission,
) -> Result<RegistrationResult, String> {
    let actor =
        RegistrationActor::Registrar(request.installation_id.ok_or("installation_id_required")?);
    update_internal(
        pool,
        contest_id,
        team_id,
        kind,
        request,
        require_grant,
        submission,
        None,
        actor,
    )
    .await
}

pub async fn update_as_admin(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    request: &UpdateRegistration,
    admin_id: Uuid,
    before: RegistrationSnapshot,
    after: RegistrationSnapshot,
) -> Result<RegistrationResult, String> {
    if request.installation_id.is_some() {
        return Err("admin_operation_has_installation_id".into());
    }
    update_internal(
        pool,
        contest_id,
        team_id,
        UpdateKind::Edit,
        request,
        false,
        Submission {
            before: Some(before),
            after: Some(after),
            ..Default::default()
        },
        None,
        RegistrationActor::Admin(admin_id),
    )
    .await
}

pub async fn resolve_conflict(
    pool: &PgPool,
    contest_id: Uuid,
    conflict_id: Uuid,
    request: &ResolutionRequest,
    actor_kind: &'static str,
    actor_id: Uuid,
) -> Result<RegistrationResult, String> {
    resolve_submission(
        pool,
        contest_id,
        conflict_id,
        request,
        actor_kind,
        actor_id,
        Submission::default(),
    )
    .await
}

pub(crate) async fn resolve_submission(
    pool: &PgPool,
    contest_id: Uuid,
    conflict_id: Uuid,
    request: &ResolutionRequest,
    actor_kind: &'static str,
    actor_id: Uuid,
    submission: Submission,
) -> Result<RegistrationResult, String> {
    let team_id: Option<Uuid> =
        sqlx::query_scalar("SELECT team_id FROM sync_conflicts WHERE id = $1 AND contest_id = $2")
            .bind(conflict_id)
            .bind(contest_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    let Some(team_id) = team_id else {
        return Err("conflict_not_found".into());
    };
    let command = UpdateRegistration {
        operation_id: request.operation_id,
        installation_id: Some(actor_id),
        base_version: request.expected_current_version,
        source_revision: Some(request.chosen_snapshot.source_revision),
        participant_changes: request.chosen_snapshot.participant_changes.clone(),
        free_comment: request.chosen_snapshot.free_comment.clone(),
        received_materials: request.chosen_snapshot.received_materials.clone(),
    };
    let actor = match actor_kind {
        "registrar" => RegistrationActor::Registrar(actor_id),
        "admin" => RegistrationActor::Admin(actor_id),
        _ => return Err("invalid_actor_kind".into()),
    };
    update_internal(
        pool,
        contest_id,
        team_id,
        UpdateKind::Resolve,
        &command,
        actor_kind == "registrar",
        Submission {
            after: Some(request.chosen_snapshot.clone()),
            ..submission
        },
        Some(ResolutionContext {
            conflict_id,
            actor_kind,
            actor_id,
        }),
        actor,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn update_internal(
    pool: &PgPool,
    contest_id: Uuid,
    team_id: Uuid,
    kind: UpdateKind,
    request: &UpdateRegistration,
    require_grant: bool,
    submission: Submission,
    resolution: Option<ResolutionContext>,
    actor: RegistrationActor,
) -> Result<RegistrationResult, String> {
    let Submission {
        before: submitted_before,
        after: submitted_after,
        occurred_at_ms,
        intake_position,
    } = submission;
    let admin_payload = (matches!(actor, RegistrationActor::Admin(_)) && resolution.is_none()).then(|| {
        serde_json::json!({"command": request, "before_snapshot": submitted_before, "after_snapshot": submitted_after})
    });
    let mut hashed_request = serde_json::json!({
        "contest_id": contest_id,
        "team_id": team_id,
        "kind": kind.as_db(),
        "request": request,
    });
    if let Some(resolution) = resolution {
        hashed_request["conflict_id"] = serde_json::json!(resolution.conflict_id);
    }
    if matches!(actor, RegistrationActor::Admin(_)) && resolution.is_none() {
        hashed_request["actor_admin_id"] = serde_json::json!(actor.id());
    }
    if let Some(before) = &submitted_before {
        hashed_request["before_snapshot"] =
            serde_json::to_value(before).map_err(|e| e.to_string())?;
    }
    if let Some(after) = &submitted_after {
        hashed_request["after_snapshot"] =
            serde_json::to_value(after).map_err(|e| e.to_string())?;
    }
    let hash = format!(
        "{:x}",
        Sha256::digest(hashed_request.to_string().as_bytes())
    );
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let team = sqlx::query(
        "SELECT source_revision FROM teams WHERE id = $1 AND contest_id = $2 FOR UPDATE",
    )
    .bind(team_id)
    .bind(contest_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let Some(team) = team else {
        return Ok(response(request, "rejected", Some("team_not_found")));
    };
    let source_revision: i64 = team.get("source_revision");
    if let Some(saved) = sqlx::query(
        "SELECT request_hash, response_payload FROM client_operations WHERE operation_id = $1",
    )
    .bind(request.operation_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?
    {
        if saved.get::<String, _>("request_hash") != hash {
            return Ok(response(request, "rejected", Some("operation_id_reused")));
        }
        return serde_json::from_value(saved.get("response_payload")).map_err(|e| e.to_string());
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
                kind: kind.as_db(),
                hash: &hash,
                payload: serde_json::to_value(request).map_err(|e| e.to_string())?,
            },
        )
        .await?;
        crate::change_feed::append(&mut tx, contest_id, team_id, &response).await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        return Ok(response);
    }
    let registration = sqlx::query(
        "SELECT id, version, free_comment FROM registrations WHERE team_id = $1 FOR UPDATE",
    )
    .bind(team_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let Some(registration) = registration else {
        return Ok(response(
            request,
            "rejected",
            Some("registration_not_found"),
        ));
    };
    let registration_id: Uuid = registration.get("id");
    let version: i64 = registration.get("version");
    let old_free_comment: String = registration.get("free_comment");
    let old_rows = sqlx::query("SELECT id, slot_no, kind, original_name_snapshot, absence_reason_text, replacement_reason_text, replacement_name, replacement_surname FROM participant_changes WHERE registration_id = $1 AND active ORDER BY slot_no FOR UPDATE")
        .bind(registration_id).fetch_all(&mut *tx).await.map_err(|e| e.to_string())?;
    let old_changes: Vec<(Uuid, RecordedChange)> =
        old_rows.iter().map(read_change).collect::<Result<_, _>>()?;
    let old_plain: Vec<RecordedChange> = old_changes
        .iter()
        .map(|(_, change)| change.clone())
        .collect();
    let material_rows = sqlx::query("SELECT mt.id, mt.key, mt.is_enabled, COALESCE(rm.received, FALSE) AS received FROM material_types mt LEFT JOIN registration_materials rm ON rm.material_type_id = mt.id AND rm.registration_id = $2 WHERE mt.contest_id = $1 ORDER BY mt.sort_order, mt.key")
        .bind(contest_id).bind(registration_id).fetch_all(&mut *tx).await.map_err(|e| e.to_string())?;
    let mut material_by_key = HashMap::new();
    let mut old_received = HashSet::new();
    for row in material_rows {
        let key: String = row.get("key");
        if row.get::<bool, _>("received") {
            old_received.insert(key.clone());
        }
        material_by_key.insert(
            key,
            (row.get::<Uuid, _>("id"), row.get::<bool, _>("is_enabled")),
        );
    }

    let current_snapshot =
        registration_conflicts::current_snapshot(&mut tx, team_id, source_revision).await?;
    let mut snapshot_error = None;
    let normalized_before = match submitted_before {
        Some(snapshot) => {
            match registration_conflicts::normalized_snapshot(&mut tx, team_id, snapshot).await {
                Ok(value) => Some(value),
                Err(reason) => {
                    snapshot_error = Some(reason);
                    None
                }
            }
        }
        None => None,
    };
    let normalized_after = match submitted_after {
        Some(snapshot) => {
            match registration_conflicts::normalized_snapshot(&mut tx, team_id, snapshot).await {
                Ok(value) => Some(value),
                Err(reason) => {
                    snapshot_error = Some(reason);
                    None
                }
            }
        }
        None => None,
    };
    let unresolved = registration_conflicts::open_for_team(&mut tx, team_id).await?;
    let resolution_already_done = if let Some(ctx) = resolution {
        let row = sqlx::query("SELECT resolved_at IS NOT NULL AS resolved FROM sync_conflicts WHERE id = $1 AND contest_id = $2 AND team_id = $3 FOR UPDATE")
            .bind(ctx.conflict_id).bind(contest_id).bind(team_id).fetch_optional(&mut *tx).await.map_err(|e| e.to_string())?;
        match row {
            Some(row) => row.get::<bool, _>("resolved"),
            None => return Ok(response(request, "rejected", Some("conflict_not_found"))),
        }
    } else {
        false
    };

    let mut result = if let Some(reason) = snapshot_error.as_deref() {
        response(request, "rejected", Some(reason))
    } else if resolution_already_done {
        response(request, "rejected", Some("conflict_already_resolved"))
    } else if resolution.is_none() && unresolved.is_some() {
        response(request, "rejected", Some("team_conflict_unresolved"))
    } else if request.base_version != version {
        response(
            request,
            if resolution.is_some() {
                "rejected"
            } else {
                "conflict"
            },
            Some("base_version_mismatch"),
        )
    } else if normalized_before
        .as_ref()
        .is_some_and(|before| before != &current_snapshot)
    {
        response(request, "conflict", Some("before_snapshot_mismatch"))
    } else if kind.full_edit() && request.source_revision != Some(source_revision) {
        response(
            request,
            if resolution.is_some() {
                "rejected"
            } else {
                "conflict"
            },
            Some("source_revision_changed"),
        )
    } else if matches!(
        kind,
        UpdateKind::ReceiveMaterials | UpdateKind::SetMaterials
    ) && (!request.participant_changes.is_empty()
        || !request.free_comment.is_empty()
        || request.source_revision.is_some())
    {
        response(request, "rejected", Some("invalid_materials_command"))
    } else if kind == UpdateKind::EditComment
        && (!request.participant_changes.is_empty()
            || !request.received_materials.is_empty()
            || request.source_revision.is_some())
    {
        response(request, "rejected", Some("invalid_comment_command"))
    } else {
        response(request, "accepted", None)
    };
    let mut new_changes = old_plain.clone();
    let mut new_received = old_received.clone();
    if result.outcome == "accepted" {
        let mut seen = HashSet::new();
        for key in &request.received_materials {
            if !seen.insert(key)
                || !material_by_key
                    .get(key)
                    .is_some_and(|(_, enabled)| *enabled)
            {
                result = response(request, "rejected", Some("invalid_material_type"));
                break;
            }
        }
        if result.outcome == "accepted" {
            if kind.full_edit() {
                let mut slots: [Option<String>; 3] = [None, None, None];
                for row in
                    sqlx::query("SELECT slot_no, original_name FROM team_slots WHERE team_id = $1")
                        .bind(team_id)
                        .fetch_all(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?
                {
                    let slot_no: i16 = row.get("slot_no");
                    slots[(slot_no - 1) as usize] = row.get("original_name");
                }
                match validate_changes(&slots, &request.participant_changes) {
                    Ok(changes) => new_changes = changes,
                    Err(reason) => result = response(request, "rejected", Some(reason)),
                }
            }
            if matches!(
                kind,
                UpdateKind::Edit | UpdateKind::Resolve | UpdateKind::SetMaterials
            ) {
                new_received.retain(|key| {
                    !material_by_key
                        .get(key)
                        .is_some_and(|(_, enabled)| *enabled)
                });
            }
            new_received.extend(request.received_materials.iter().cloned());
        }
        if result.outcome == "accepted"
            && new_changes == old_plain
            && new_received == old_received
            && (kind != UpdateKind::Resolve)
            && (!kind.changes_comment() || request.free_comment.trim() == old_free_comment)
        {
            result = response(request, "rejected", Some("no_changes"));
        }
    }
    result.registration_id = Some(registration_id);
    result.version = Some(if result.outcome == "accepted" {
        version + 1
    } else {
        version
    });
    result.status = Some(
        registration_status(
            if result.outcome == "accepted" {
                &new_changes
            } else {
                &old_plain
            },
            if kind.changes_comment() && result.outcome == "accepted" {
                &request.free_comment
            } else {
                &old_free_comment
            },
        )
        .into(),
    );
    result.current_source_revision = Some(source_revision);

    if result.outcome == "accepted"
        && let Some(after) = &normalized_after
    {
        let mut projected = current_snapshot.clone();
        projected.version = version + 1;
        if kind.full_edit() {
            projected.participant_changes = new_changes
                .iter()
                .cloned()
                .map(registration_conflicts::recorded_as_input)
                .collect();
        }
        if kind.changes_comment() {
            projected.free_comment = request.free_comment.trim().to_owned();
        }
        if matches!(
            kind,
            UpdateKind::Edit
                | UpdateKind::Resolve
                | UpdateKind::SetMaterials
                | UpdateKind::ReceiveMaterials
        ) {
            projected.received_materials = new_received.iter().cloned().collect();
        }
        projected.normalize();
        let mut comparable = after.clone();
        if kind == UpdateKind::Resolve && comparable.version == version {
            comparable.version = version + 1;
        }
        if comparable != projected {
            result = response(request, "rejected", Some("after_snapshot_mismatch"));
        }
    }

    let conflict_states = if result.outcome == "conflict" && actor.installation_id().is_some() {
        let base = match normalized_before.clone() {
            Some(value) => value,
            None => match registration_conflicts::historical_snapshot(
                &mut tx,
                team_id,
                request.base_version,
                source_revision,
            )
            .await
            {
                Ok(value) => value,
                Err(_) => {
                    result = response(request, "rejected", Some("base_snapshot_unavailable"));
                    current_snapshot.clone()
                }
            },
        };
        if result.outcome == "conflict" {
            let proposed = if let Some(value) = normalized_after.clone() {
                value
            } else {
                let mut value = base.clone();
                value.version = base.version + 1;
                if kind.full_edit() {
                    value.participant_changes = request.participant_changes.clone();
                }
                if kind.changes_comment() {
                    value.free_comment = request.free_comment.clone();
                }
                if matches!(
                    kind,
                    UpdateKind::Edit | UpdateKind::SetMaterials | UpdateKind::ReceiveMaterials
                ) {
                    value.received_materials = request.received_materials.clone();
                }
                registration_conflicts::normalized_snapshot(&mut tx, team_id, value).await?
            };
            let id = Uuid::new_v4();
            result.conflict_id = Some(id);
            Some((id, base, proposed))
        } else {
            None
        }
    } else {
        None
    };
    let payload = match admin_payload {
        Some(payload) => payload,
        None => serde_json::to_value(request).map_err(|e| e.to_string())?,
    };
    let response_payload = serde_json::to_value(&result).map_err(|e| e.to_string())?;
    let inserted = sqlx::query("INSERT INTO client_operations (operation_id, installation_id, actor_admin_id, contest_id, team_id, kind, request_hash, request_payload, outcome, response_payload) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT (operation_id) DO NOTHING RETURNING operation_id")
        .bind(request.operation_id)
        .bind(actor.installation_id())
        .bind(actor.admin_id())
        .bind(contest_id).bind(team_id)
        .bind(kind.as_db()).bind(&hash).bind(payload).bind(&result.outcome).bind(response_payload)
        .fetch_optional(&mut *tx).await.map_err(|e| e.to_string())?;
    if inserted.is_none() {
        let saved = sqlx::query(
            "SELECT request_hash, response_payload FROM client_operations WHERE operation_id = $1",
        )
        .bind(request.operation_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        if saved.get::<String, _>("request_hash") != hash {
            return Ok(response(request, "rejected", Some("operation_id_reused")));
        }
        return serde_json::from_value(saved.get("response_payload")).map_err(|e| e.to_string());
    }
    if let Some((id, base, proposed)) = conflict_states {
        registration_conflicts::record(
            &mut tx,
            contest_id,
            team_id,
            id,
            request.operation_id,
            actor.installation_id().ok_or("registrar_required")?,
            &base,
            &current_snapshot,
            &proposed,
        )
        .await?;
    }
    if result.outcome == "accepted" {
        let next_version = version + 1;
        let actor_kind = actor.kind();
        let actor_id = actor.id();
        if kind.changes_comment() {
            sqlx::query("UPDATE registrations SET free_comment = $2, version = $3, last_changed_by_kind = $4, last_changed_by_id = $5, updated_at = now() WHERE id = $1")
                .bind(registration_id).bind(request.free_comment.trim()).bind(next_version).bind(actor_kind).bind(actor_id)
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
            if kind.full_edit() {
                for (id, old) in &old_changes {
                    match new_changes.iter().find(|new| new.slot_no == old.slot_no) {
                        Some(new) if new == old => {}
                        _ => {
                            crate::replacement_badges::cancel_unfinished_as(
                                &mut tx, *id, actor_kind, actor_id,
                            )
                            .await?;
                            sqlx::query("UPDATE participant_changes SET active = FALSE, updated_at = now() WHERE id = $1")
                            .bind(id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
                        }
                    }
                }
                for new in &new_changes {
                    if old_changes.iter().any(|(_, old)| old == new) {
                        continue;
                    }
                    let change_id = Uuid::new_v4();
                    sqlx::query("INSERT INTO participant_changes (id, registration_id, slot_no, kind, original_name_snapshot, absence_reason_text, replacement_reason_text, replacement_name, replacement_surname) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
                    .bind(change_id).bind(registration_id).bind(new.slot_no).bind(new.kind.as_db())
                    .bind(&new.original_name_snapshot).bind(&new.absence_reason_text)
                    .bind(&new.replacement_reason_text).bind(&new.replacement_name).bind(&new.replacement_surname)
                    .execute(&mut *tx).await.map_err(|e| e.to_string())?;
                    crate::replacement_badges::create_as(
                        &mut tx, contest_id, team_id, change_id, new, actor_kind, actor_id,
                    )
                    .await?;
                }
            }
        } else {
            sqlx::query("UPDATE registrations SET version = $2, last_changed_by_kind = $3, last_changed_by_id = $4, updated_at = now() WHERE id = $1")
                .bind(registration_id).bind(next_version).bind(actor_kind).bind(actor_id)
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
        for (key, (material_id, enabled)) in &material_by_key {
            if !enabled || old_received.contains(key) == new_received.contains(key) {
                continue;
            }
            sqlx::query("INSERT INTO registration_materials (registration_id, material_type_id, received, updated_by, updated_by_admin_id) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (registration_id, material_type_id) DO UPDATE SET received = EXCLUDED.received, updated_by = EXCLUDED.updated_by, updated_by_admin_id = EXCLUDED.updated_by_admin_id, updated_at = now()")
                .bind(registration_id).bind(material_id).bind(new_received.contains(key))
                .bind((actor_kind == "registrar").then_some(actor_id))
                .bind((actor_kind == "admin").then_some(actor_id))
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
        let free = if kind.changes_comment() {
            request.free_comment.trim()
        } else {
            old_free_comment.as_str()
        };
        let mut before_materials: Vec<_> = old_received.iter().cloned().collect();
        before_materials.sort();
        let mut after_materials: Vec<_> = new_received.iter().cloned().collect();
        after_materials.sort();
        sqlx::query("INSERT INTO registration_audit (id, registration_id, operation_id, actor_installation_id, actor_admin_id, action, before_state, after_state) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(Uuid::new_v4()).bind(registration_id).bind(request.operation_id)
            .bind((actor_kind == "registrar").then_some(actor_id)).bind((actor_kind == "admin").then_some(actor_id)).bind(kind.as_db())
            .bind(serde_json::json!({"version": version, "participant_changes": old_plain, "free_comment": old_free_comment, "received_materials": before_materials, "status": registration_status(&old_plain, &old_free_comment), "comment": registration_comment(&old_plain, &old_free_comment)}))
            .bind(serde_json::json!({"version": next_version, "participant_changes": new_changes, "free_comment": free, "received_materials": after_materials, "status": registration_status(&new_changes, free), "comment": registration_comment(&new_changes, free)}))
            .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        if let Some(ctx) = resolution {
            let mut resolved = current_snapshot.clone();
            resolved.version = next_version;
            resolved.participant_changes = new_changes
                .iter()
                .cloned()
                .map(registration_conflicts::recorded_as_input)
                .collect();
            resolved.free_comment = free.to_owned();
            resolved.received_materials = after_materials;
            resolved.normalize();
            sqlx::query("UPDATE sync_conflicts SET resolved_at = now(), resolved_by_kind = $2, resolved_by_id = $3, resolution_operation_id = $4, resolution = $5 WHERE id = $1 AND resolved_at IS NULL")
                .bind(ctx.conflict_id).bind(ctx.actor_kind).bind(ctx.actor_id).bind(request.operation_id)
                .bind(serde_json::to_value(&resolved).map_err(|e| e.to_string())?)
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
        sqlx::query("UPDATE sheets_outbox SET desired_version = $2, state = CASE WHEN state = 'blocked' THEN state ELSE 'pending' END, next_attempt_at = now(), lease_until = NULL, updated_at = now() WHERE team_id = $1")
            .bind(team_id).bind(next_version).execute(&mut *tx).await.map_err(|e| e.to_string())?;
        crate::team_events::append_registration(
            &mut tx,
            request.operation_id,
            occurred_at_ms,
            intake_position,
        )
        .await?;
    }
    crate::change_feed::append(&mut tx, contest_id, team_id, &result).await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(result)
}
