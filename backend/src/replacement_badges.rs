//! Transactional badge side effects of accepted participant replacements.
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

use crate::registration_domain::{ChangeKind, RecordedChange};

pub async fn create(
    tx: &mut Transaction<'_, Postgres>,
    contest_id: Uuid,
    team_id: Uuid,
    participant_change_id: Uuid,
    change: &RecordedChange,
    actor_installation_id: Uuid,
) -> Result<Option<Uuid>, String> {
    create_as(
        tx,
        contest_id,
        team_id,
        participant_change_id,
        change,
        "registrar",
        actor_installation_id,
    )
    .await
}

pub async fn create_as(
    tx: &mut Transaction<'_, Postgres>,
    contest_id: Uuid,
    team_id: Uuid,
    participant_change_id: Uuid,
    change: &RecordedChange,
    actor_kind: &str,
    actor_id: Uuid,
) -> Result<Option<Uuid>, String> {
    if change.kind != ChangeKind::Replacement {
        return Ok(None);
    }
    let config = sqlx::query("SELECT c.badge_sheet_id, c.replacement_badge_category, c.name AS contest_name, t.number, t.univ, t.name AS team_name FROM contests c JOIN teams t ON t.contest_id = c.id WHERE c.id = $1 AND t.id = $2")
        .bind(contest_id).bind(team_id).fetch_one(&mut **tx).await.map_err(|e| e.to_string())?;
    let (Some(sheet_id), Some(category_name)): (Option<Uuid>, Option<String>) = (
        config.get("badge_sheet_id"),
        config.get("replacement_badge_category"),
    ) else {
        return Ok(None);
    };
    let category_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM badge_categories WHERE badge_sheet_id = $1 AND name = $2",
    )
    .bind(sheet_id)
    .bind(&category_name)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| format!("Automatic badge category {category_name:?} is unavailable"))?;
    let author_id = (actor_kind == "registrar").then_some(actor_id);
    let author_name: Option<String> = match actor_kind {
        "registrar" => sqlx::query_scalar(
            "SELECT display_name || '#' || public_code FROM registrar_installations WHERE id = $1",
        )
        .bind(actor_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| e.to_string())?,
        "admin" => {
            sqlx::query_scalar("SELECT 'admin:' || username FROM admin_accounts WHERE id = $1")
                .bind(actor_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| e.to_string())?
        }
        _ => return Err("invalid_badge_actor_kind".into()),
    };
    let author_name = author_name.ok_or("badge_actor_not_found")?;
    let request_id = Uuid::new_v4();
    let number: String = config.get("number");
    let univ: String = config.get("univ");
    let team: String = config.get("team_name");
    let contest: String = config.get("contest_name");
    sqlx::query("INSERT INTO badge_requests (id, badge_sheet_id, contest_id, source, participant_change_id, category_id, number, name, surname, univ, team, status, created_by, created_by_name, last_updated_by, contest_name_snapshot) VALUES ($1,$2,$3,'replacement',$4,$5,$6,$7,$8,$9,$10,'Pending',$11,$12,$13,$14)")
        .bind(request_id).bind(sheet_id).bind(contest_id).bind(participant_change_id).bind(category_id)
        .bind(&number).bind(&change.replacement_name).bind(&change.replacement_surname)
        .bind(&univ).bind(&team).bind(author_id).bind(&author_name).bind(&author_name).bind(&contest)
        .execute(&mut **tx).await.map_err(|e| e.to_string())?;
    sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, actor_admin_id, after_state) VALUES ($1,$2,'created',$3,$4,$5)")
        .bind(Uuid::new_v4()).bind(request_id).bind(author_id).bind((actor_kind == "admin").then_some(actor_id))
        .bind(serde_json::json!({"id":request_id,"source":"replacement","participant_change_id":participant_change_id,
            "category":category_name,"number":number,"name":change.replacement_name,
            "surname":change.replacement_surname,"univ":univ,"team":team,"contest":contest,"status":"Pending"}))
        .execute(&mut **tx).await.map_err(|e| e.to_string())?;
    sqlx::query("INSERT INTO badge_outbox (id, badge_request_id) VALUES ($1,$2)")
        .bind(Uuid::new_v4())
        .bind(request_id)
        .execute(&mut **tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Some(request_id))
}

pub async fn cancel_unfinished(
    tx: &mut Transaction<'_, Postgres>,
    participant_change_id: Uuid,
    actor_installation_id: Uuid,
) -> Result<Vec<Uuid>, String> {
    cancel_unfinished_as(
        tx,
        participant_change_id,
        "registrar",
        actor_installation_id,
    )
    .await
}

pub async fn cancel_unfinished_as(
    tx: &mut Transaction<'_, Postgres>,
    participant_change_id: Uuid,
    actor_kind: &str,
    actor_id: Uuid,
) -> Result<Vec<Uuid>, String> {
    let rows = sqlx::query("SELECT r.id, r.status, r.version, r.cancel_after_delivery, o.delivered_version, o.desired_version, o.state FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.participant_change_id = $1 AND r.source = 'replacement' AND COALESCE(r.observed_status, r.status) IN ('Pending','Accepted') FOR UPDATE OF r, o")
        .bind(participant_change_id).fetch_all(&mut **tx).await.map_err(|e| e.to_string())?;
    let author_name: Option<String> = match actor_kind {
        "registrar" => sqlx::query_scalar(
            "SELECT display_name || '#' || public_code FROM registrar_installations WHERE id = $1",
        )
        .bind(actor_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| e.to_string())?,
        "admin" => {
            sqlx::query_scalar("SELECT 'admin:' || username FROM admin_accounts WHERE id = $1")
                .bind(actor_id)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|e| e.to_string())?
        }
        _ => return Err("invalid_badge_actor_kind".into()),
    };
    let author_name = author_name.ok_or("badge_actor_not_found")?;
    let registrar_id = (actor_kind == "registrar").then_some(actor_id);
    let admin_id = (actor_kind == "admin").then_some(actor_id);
    let mut cancelled = Vec::new();
    for row in rows {
        let id: Uuid = row.get("id");
        let old_status: String = row.get("status");
        let delivered_version: i64 = row.get("delivered_version");
        let desired_version: i64 = row.get("desired_version");
        let state: String = row.get("state");
        if delivered_version > 0 && (desired_version != delivered_version || state != "delivered") {
            if !row.get::<bool, _>("cancel_after_delivery") {
                sqlx::query("UPDATE badge_requests SET cancel_after_delivery = TRUE, cancel_after_delivery_actor_id = $2, cancel_after_delivery_admin_id = $3, updated_at = now() WHERE id = $1")
                    .bind(id).bind(registrar_id).bind(admin_id).execute(&mut **tx).await.map_err(|e| e.to_string())?;
                sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, actor_admin_id, before_state, after_state) VALUES ($1,$2,'cancel_queued',$3,$4,$5,$6)")
                    .bind(Uuid::new_v4()).bind(id).bind(registrar_id).bind(admin_id)
                    .bind(serde_json::json!({"status":old_status,"version":row.get::<i64, _>("version")}))
                    .bind(serde_json::json!({"cancel_after_delivery":true,"pending_status":old_status}))
                    .execute(&mut **tx).await.map_err(|e| e.to_string())?;
            }
            cancelled.push(id);
            continue;
        }
        let next_version: i64 = row.get::<i64, _>("version") + 1;
        sqlx::query("UPDATE badge_requests SET status = 'Cancelled', version = $2, last_updated_by = $3, row_updated_at = now(), updated_at = now() WHERE id = $1")
            .bind(id).bind(next_version).bind(&author_name).execute(&mut **tx).await.map_err(|e| e.to_string())?;
        sqlx::query("UPDATE badge_outbox SET desired_status = 'Cancelled', desired_version = $2, state = CASE WHEN state = 'blocked' THEN state ELSE 'pending' END, next_attempt_at = now(), lease_until = NULL, updated_at = now() WHERE badge_request_id = $1")
            .bind(id).bind(next_version).execute(&mut **tx).await.map_err(|e| e.to_string())?;
        sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, actor_admin_id, before_state, after_state) VALUES ($1,$2,'cancelled',$3,$4,$5,$6)")
            .bind(Uuid::new_v4()).bind(id).bind(registrar_id).bind(admin_id)
            .bind(serde_json::json!({"status":old_status,"version":next_version-1}))
            .bind(serde_json::json!({"status":"Cancelled","version":next_version}))
            .execute(&mut **tx).await.map_err(|e| e.to_string())?;
        cancelled.push(id);
    }
    Ok(cancelled)
}

pub async fn finish_queued_cancellation(
    tx: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    delivered_status: &str,
) -> Result<(), String> {
    let row = sqlx::query("SELECT version, cancel_after_delivery_actor_id, cancel_after_delivery_admin_id FROM badge_requests WHERE id = $1 AND cancel_after_delivery FOR UPDATE")
        .bind(request_id).fetch_optional(&mut **tx).await.map_err(|e| e.to_string())?;
    let Some(row) = row else {
        return Ok(());
    };
    let registrar_id: Option<Uuid> = row.get("cancel_after_delivery_actor_id");
    let admin_id: Option<Uuid> = row.get("cancel_after_delivery_admin_id");
    let author_name: Option<String> = if let Some(id) = registrar_id {
        sqlx::query_scalar(
            "SELECT display_name || '#' || public_code FROM registrar_installations WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|e| e.to_string())?
    } else if let Some(id) = admin_id {
        sqlx::query_scalar("SELECT 'admin:' || username FROM admin_accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await
            .map_err(|e| e.to_string())?
    } else {
        None
    };
    let author_name = author_name.ok_or("Queued cancellation actor is missing")?;
    let next_version: i64 = row.get::<i64, _>("version") + 1;
    let cancel = ["Pending", "Accepted"].contains(&delivered_status);
    if cancel {
        sqlx::query("UPDATE badge_requests SET status = 'Cancelled', version = $2, last_updated_by = $3, row_updated_at = now(), cancel_after_delivery = FALSE, cancel_after_delivery_actor_id = NULL, cancel_after_delivery_admin_id = NULL, updated_at = now() WHERE id = $1")
            .bind(request_id).bind(next_version).bind(&author_name).execute(&mut **tx).await.map_err(|e| e.to_string())?;
        sqlx::query("UPDATE badge_outbox SET desired_status = 'Cancelled', desired_version = $2, state = 'pending', attempts = 0, next_attempt_at = now(), last_error = NULL, updated_at = now() WHERE badge_request_id = $1")
            .bind(request_id).bind(next_version).execute(&mut **tx).await.map_err(|e| e.to_string())?;
    } else {
        sqlx::query("UPDATE badge_requests SET cancel_after_delivery = FALSE, cancel_after_delivery_actor_id = NULL, cancel_after_delivery_admin_id = NULL, updated_at = now() WHERE id = $1")
            .bind(request_id).execute(&mut **tx).await.map_err(|e| e.to_string())?;
    }
    sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, actor_installation_id, actor_admin_id, before_state, after_state) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(Uuid::new_v4()).bind(request_id)
        .bind(if cancel { "cancelled" } else { "cancel_skipped" })
        .bind(registrar_id).bind(admin_id)
        .bind(serde_json::json!({"status":delivered_status,"version":next_version-1,"cancel_after_delivery":true}))
        .bind(serde_json::json!({"status":if cancel { "Cancelled" } else { delivered_status },"version":if cancel {next_version} else {next_version-1},"cancel_after_delivery":false}))
        .execute(&mut **tx).await.map_err(|e| e.to_string())?;
    Ok(())
}
