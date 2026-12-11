use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::{
    import::{ColumnMapping, ImportConfig, SourceTeam},
    registration_domain::{ChangeKind, RecordedChange},
};

#[derive(Serialize)]
pub struct ImportSummary {
    pub contest_id: Uuid,
    pub teams: usize,
    pub numbers: Vec<String>,
    pub source_digest: String,
    pub already_imported: bool,
    pub configuration_changed: bool,
}

pub async fn import_teams(
    pool: &PgPool,
    config: &ImportConfig,
    spreadsheet_id: &str,
    teams: &[SourceTeam],
    apply: bool,
) -> Result<ImportSummary, String> {
    import_teams_with_actor(pool, config, spreadsheet_id, teams, apply, None).await
}

pub async fn import_teams_with_actor(
    pool: &PgPool,
    config: &ImportConfig,
    spreadsheet_id: &str,
    teams: &[SourceTeam],
    apply: bool,
    actor_id: Option<Uuid>,
) -> Result<ImportSummary, String> {
    if config.contest_name.trim().is_empty() {
        return Err("Contest name is empty".into());
    }
    let mut transaction = pool.begin().await.map_err(|e| e.to_string())?;
    let contest = sqlx::query("SELECT name FROM contests WHERE id = $1 FOR UPDATE")
        .bind(config.contest_id)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|e| e.to_string())?;
    let name_changed = contest
        .as_ref()
        .is_some_and(|row| row.get::<String, _>("name") != config.contest_name);
    let binding = sqlx::query("SELECT spreadsheet_id, sheet_gid, source_sheet_gid, column_mapping FROM checkin_bindings WHERE contest_id = $1")
        .bind(config.contest_id).fetch_optional(&mut *transaction).await.map_err(|e| e.to_string())?;
    let mut binding_changed = false;
    if let Some(row) = binding.as_ref() {
        let stored_id: String = row.get("spreadsheet_id");
        let gid: i64 = row.get("sheet_gid");
        let mapping: serde_json::Value = row.get("column_mapping");
        let previous: ColumnMapping =
            serde_json::from_value(mapping.clone()).map_err(|e| e.to_string())?;
        if previous.material_columns != config.columns.material_columns {
            return Err("Contest materials are fixed after initial import".into());
        }
        binding_changed = stored_id != spreadsheet_id
            || gid != config.sheet_gid
            || row.get::<Option<i64>, _>("source_sheet_gid") != config.source_sheet_gid
            || mapping != serde_json::to_value(&config.columns).map_err(|e| e.to_string())?;
    }
    if name_changed || binding_changed {
        let registered: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM registrations r JOIN teams t ON t.id = r.team_id WHERE t.contest_id = $1)")
            .bind(config.contest_id).fetch_one(&mut *transaction).await.map_err(|e| e.to_string())?;
        if registered {
            return Err("Contest has registrations; mapping or name changes require administrative reconciliation".into());
        }
    }
    let existing_rows =
        sqlx::query("SELECT number, last_source_hash FROM teams WHERE contest_id = $1")
            .bind(config.contest_id)
            .fetch_all(&mut *transaction)
            .await
            .map_err(|e| e.to_string())?;
    let existing: HashMap<String, Option<String>> = existing_rows
        .into_iter()
        .map(|row| (row.get("number"), row.get("last_source_hash")))
        .collect();
    if !existing.is_empty() {
        if existing.len() != teams.len()
            || teams
                .iter()
                .any(|team| existing.get(&team.number) != Some(&Some(team.source_hash.clone())))
        {
            return Err(
                "CHECK-IN differs from imported teams; administrative update preview is required"
                    .into(),
            );
        }
    } else if contest.is_some() && binding.is_some() {
        return Err(
            "Existing CHECK-IN binding has no teams; administrative repair is required".into(),
        );
    }
    let summary = ImportSummary {
        contest_id: config.contest_id,
        teams: teams.len(),
        numbers: teams.iter().map(|team| team.number.clone()).collect(),
        source_digest: crate::import::source_digest(config, teams),
        already_imported: !existing.is_empty(),
        configuration_changed: name_changed || binding_changed,
    };
    if !apply {
        return Ok(summary);
    }
    if contest.is_none() {
        sqlx::query("INSERT INTO contests (id, name) VALUES ($1, $2)")
            .bind(config.contest_id)
            .bind(&config.contest_name)
            .execute(&mut *transaction)
            .await
            .map_err(|e| e.to_string())?;
    }
    if name_changed {
        sqlx::query("UPDATE contests SET name = $2, updated_at = now() WHERE id = $1")
            .bind(config.contest_id)
            .bind(&config.contest_name)
            .execute(&mut *transaction)
            .await
            .map_err(|e| e.to_string())?;
    }
    if binding.is_none() {
        sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, source_sheet_gid, spreadsheet_url, column_mapping, last_checked_at, last_imported_at) VALUES ($1, $2, $3, $4, $5, $6, now(), now())")
            .bind(config.contest_id).bind(spreadsheet_id).bind(config.sheet_gid).bind(config.source_sheet_gid).bind(&config.spreadsheet_url).bind(serde_json::to_value(&config.columns).map_err(|e| e.to_string())?).execute(&mut *transaction).await.map_err(|e| e.to_string())?;
    } else if binding_changed {
        sqlx::query("UPDATE checkin_bindings SET spreadsheet_id = $2, sheet_gid = $3, source_sheet_gid = $4, spreadsheet_url = $5, column_mapping = $6, mapping_version = mapping_version + 1, last_checked_at = now(), last_imported_at = now() WHERE contest_id = $1")
            .bind(config.contest_id).bind(spreadsheet_id).bind(config.sheet_gid).bind(config.source_sheet_gid).bind(&config.spreadsheet_url).bind(serde_json::to_value(&config.columns).map_err(|e| e.to_string())?).execute(&mut *transaction).await.map_err(|e| e.to_string())?;
    } else {
        sqlx::query("UPDATE checkin_bindings SET last_checked_at = now(), last_imported_at = now() WHERE contest_id = $1")
            .bind(config.contest_id).execute(&mut *transaction).await.map_err(|e| e.to_string())?;
    }
    for (sort_order, key) in config.columns.material_columns.iter().enumerate() {
        sqlx::query("INSERT INTO material_types (id, contest_id, key, display_name, sort_order) VALUES ($1, $2, $3, $3, $4) ON CONFLICT (contest_id, key) DO NOTHING")
            .bind(Uuid::new_v4())
            .bind(config.contest_id)
            .bind(key)
            .bind(sort_order as i32)
            .execute(&mut *transaction)
            .await
            .map_err(|e| e.to_string())?;
    }
    if existing.is_empty() {
        for team in teams {
            let team_id = Uuid::new_v4();
            sqlx::query("INSERT INTO teams (id, contest_id, number, univ, name, organizer_comment, source_revision, last_source_hash) VALUES ($1, $2, $3, $4, $5, $6, 1, $7)")
                .bind(team_id).bind(config.contest_id).bind(&team.number).bind(&team.univ).bind(&team.name).bind(&team.organizer_comment).bind(&team.source_hash).execute(&mut *transaction).await.map_err(|e| e.to_string())?;
            for (index, slot) in team.slots.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO team_slots (team_id, slot_no, original_name) VALUES ($1, $2, $3)",
                )
                .bind(team_id)
                .bind((index + 1) as i16)
                .bind(slot)
                .execute(&mut *transaction)
                .await
                .map_err(|e| e.to_string())?;
            }
        }
    }
    if let Some(actor_id) = actor_id
        .filter(|_| contest.is_none() || name_changed || binding.is_none() || binding_changed)
    {
        let before = binding.as_ref().map(|row| {
            serde_json::json!({
                "name": contest.as_ref().map(|c| c.get::<String, _>("name")),
                "spreadsheet_id": row.get::<String, _>("spreadsheet_id"),
                "sheet_gid": row.get::<i64, _>("sheet_gid"),
                "mapping": row.get::<serde_json::Value, _>("column_mapping")
            })
        });
        let after = serde_json::json!({"name": config.contest_name, "spreadsheet_id": spreadsheet_id,
            "sheet_gid": config.sheet_gid, "mapping": config.columns});
        sqlx::query("INSERT INTO contest_config_audit (id, contest_id, actor_id, action, before_json, after_json) VALUES ($1, $2, $3, 'checkin_config', $4, $5)")
            .bind(Uuid::new_v4()).bind(config.contest_id).bind(actor_id).bind(before).bind(after)
            .execute(&mut *transaction).await.map_err(|e| e.to_string())?;
    }
    transaction.commit().await.map_err(|e| e.to_string())?;
    Ok(summary)
}

#[derive(Serialize)]
pub struct TeamSnapshot {
    pub id: Uuid,
    pub number: String,
    pub univ: String,
    pub name: String,
    pub organizer_comment: String,
    pub slots: [Option<String>; 3],
    pub source_revision: i64,
    pub registration_id: Option<Uuid>,
    pub registration_version: Option<i64>,
    pub free_comment: String,
    pub participant_changes: Vec<RecordedChange>,
    pub received_materials: Vec<String>,
    pub sheets_state: Option<String>,
}

#[derive(Serialize)]
pub struct MaterialTypeSnapshot {
    pub key: String,
    pub display_name: String,
    pub is_enabled: bool,
}

#[derive(Serialize)]
pub struct ContestSnapshot {
    pub id: Uuid,
    pub name: String,
    pub automatic_badges_configured: bool,
    pub material_types: Vec<MaterialTypeSnapshot>,
    pub teams: Vec<TeamSnapshot>,
}

pub async fn snapshot(
    pool: &PgPool,
    contest_id: Uuid,
) -> Result<Option<ContestSnapshot>, sqlx::Error> {
    snapshot_on(&mut *pool.acquire().await?, contest_id).await
}

pub(crate) async fn snapshot_on(
    connection: &mut sqlx::PgConnection,
    contest_id: Uuid,
) -> Result<Option<ContestSnapshot>, sqlx::Error> {
    let contest = sqlx::query("SELECT name, badge_sheet_id IS NOT NULL AND replacement_badge_category IS NOT NULL AS automatic_badges_configured FROM contests WHERE id = $1")
        .bind(contest_id)
        .fetch_optional(&mut *connection)
        .await?;
    let Some(contest) = contest else {
        return Ok(None);
    };
    let rows = sqlx::query("SELECT t.id, t.number, t.univ, t.name, t.organizer_comment, t.source_revision, r.id AS registration_id, r.version AS registration_version, r.free_comment, o.state AS sheets_state, s.slot_no, s.original_name FROM teams t LEFT JOIN registrations r ON r.team_id = t.id LEFT JOIN sheets_outbox o ON o.team_id = t.id LEFT JOIN team_slots s ON s.team_id = t.id WHERE t.contest_id = $1 ORDER BY t.number, s.slot_no")
        .bind(contest_id).fetch_all(&mut *connection).await?;
    let mut teams: Vec<TeamSnapshot> = Vec::new();
    for row in rows {
        let id: Uuid = row.get("id");
        if teams.last().is_none_or(|team| team.id != id) {
            teams.push(TeamSnapshot {
                id,
                number: row.get("number"),
                univ: row.get("univ"),
                name: row.get("name"),
                organizer_comment: row.get("organizer_comment"),
                slots: [None, None, None],
                source_revision: row.get("source_revision"),
                registration_id: row.get("registration_id"),
                registration_version: row.get("registration_version"),
                free_comment: row
                    .get::<Option<String>, _>("free_comment")
                    .unwrap_or_default(),
                participant_changes: Vec::new(),
                received_materials: Vec::new(),
                sheets_state: row.get("sheets_state"),
            });
        }
        if let Some(slot_no) = row.get::<Option<i16>, _>("slot_no") {
            teams.last_mut().expect("team inserted").slots[(slot_no - 1) as usize] =
                row.get("original_name");
        }
    }
    let indices: HashMap<Uuid, usize> = teams
        .iter()
        .enumerate()
        .map(|(index, team)| (team.id, index))
        .collect();
    let change_rows = sqlx::query("SELECT t.id AS team_id, pc.slot_no, pc.kind, pc.original_name_snapshot, pc.absence_reason_text, pc.replacement_reason_text, pc.replacement_name, pc.replacement_surname FROM participant_changes pc JOIN registrations r ON r.id = pc.registration_id JOIN teams t ON t.id = r.team_id WHERE t.contest_id = $1 AND pc.active ORDER BY t.number, pc.slot_no")
        .bind(contest_id).fetch_all(&mut *connection).await?;
    for row in change_rows {
        let team_id: Uuid = row.get("team_id");
        let kind: String = row.get("kind");
        teams[indices[&team_id]]
            .participant_changes
            .push(RecordedChange {
                slot_no: row.get("slot_no"),
                kind: ChangeKind::from_db(&kind).expect("kind constrained by database"),
                original_name_snapshot: row.get("original_name_snapshot"),
                absence_reason_text: row.get("absence_reason_text"),
                replacement_reason_text: row.get("replacement_reason_text"),
                replacement_name: row.get("replacement_name"),
                replacement_surname: row.get("replacement_surname"),
            });
    }
    let received_rows = sqlx::query("SELECT t.id AS team_id, mt.key FROM registration_materials rm JOIN registrations r ON r.id = rm.registration_id JOIN teams t ON t.id = r.team_id JOIN material_types mt ON mt.id = rm.material_type_id WHERE t.contest_id = $1 AND rm.received ORDER BY mt.sort_order, mt.key")
        .bind(contest_id).fetch_all(&mut *connection).await?;
    for row in received_rows {
        let team_id: Uuid = row.get("team_id");
        teams[indices[&team_id]]
            .received_materials
            .push(row.get("key"));
    }
    let material_types = sqlx::query(
        "SELECT key, is_enabled FROM material_types WHERE contest_id = $1 ORDER BY sort_order, key",
    )
    .bind(contest_id)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .map(|row| {
        let key: String = row.get("key");
        MaterialTypeSnapshot {
            display_name: key.clone(),
            key,
            is_enabled: row.get("is_enabled"),
        }
    })
    .collect();
    Ok(Some(ContestSnapshot {
        id: contest_id,
        name: contest.get("name"),
        automatic_badges_configured: contest.get("automatic_badges_configured"),
        material_types,
        teams,
    }))
}
