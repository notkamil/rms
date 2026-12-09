use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::{
    change_feed,
    import::{ColumnMapping, ImportConfig},
    registration_domain::{ChangeKind, RecordedChange, registration_comment, registration_status},
    sheets,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckinProjection {
    pub status: String,
    pub comment: String,
    pub materials: Vec<(String, String)>,
    #[serde(default)]
    pub metadata: Option<(String, String)>,
}

#[derive(Debug)]
pub enum DeliveryFailure {
    Retry(String),
    Blocked(String),
    ExternalEdit(CheckinProjection),
}

#[derive(Clone)]
struct OutboxItem {
    id: Uuid,
    team_id: Uuid,
    desired_version: i64,
    attempts: i32,
    config: ImportConfig,
    spreadsheet_id: String,
    number: String,
    previous: Option<CheckinProjection>,
    approved_observed: Option<CheckinProjection>,
}

trait CheckinSink: Send + Sync {
    async fn deliver(
        &self,
        item: &OutboxItem,
        desired: &CheckinProjection,
    ) -> Result<(), DeliveryFailure>;
}

struct GoogleSink<'a> {
    allowed_id: &'a str,
    credential_path: &'a str,
}

impl CheckinSink for GoogleSink<'_> {
    async fn deliver(
        &self,
        item: &OutboxItem,
        desired: &CheckinProjection,
    ) -> Result<(), DeliveryFailure> {
        let (title, rows) =
            sheets::read_checkin_tab(&item.config, self.allowed_id, self.credential_path)
                .await
                .map_err(DeliveryFailure::Retry)?;
        let cells = prepare_cells(
            &title,
            &rows,
            &item.config.columns,
            &item.number,
            item.approved_observed.as_ref().or(item.previous.as_ref()),
            desired,
        )?;
        if !cells.is_empty() {
            sheets::write_cells(
                &item.spreadsheet_id,
                self.allowed_id,
                &cells,
                self.credential_path,
            )
            .await
            .map_err(DeliveryFailure::Retry)?;
        }
        let (_, verified_rows) =
            sheets::read_checkin_tab(&item.config, self.allowed_id, self.credential_path)
                .await
                .map_err(DeliveryFailure::Retry)?;
        let observed = find_projection(&verified_rows, &item.config.columns, &item.number)?;
        if &observed != desired {
            return Err(DeliveryFailure::Retry(
                "CHECK-IN verification did not match the desired output".into(),
            ));
        }
        Ok(())
    }
}

fn headers(
    rows: &[Vec<String>],
    mapping: &ColumnMapping,
) -> Result<HashMap<String, usize>, DeliveryFailure> {
    let first = rows
        .first()
        .ok_or_else(|| DeliveryFailure::Blocked("CHECK-IN header row is missing".into()))?;
    let names = std::iter::once(&mapping.number)
        .chain([&mapping.registration_status, &mapping.registration_comment])
        .chain(mapping.material_columns.iter())
        .chain(mapping.last_updated.iter())
        .chain(mapping.by_whom.iter());
    let mut indices = HashMap::new();
    for name in names {
        let matches: Vec<_> = first
            .iter()
            .enumerate()
            .filter(|(_, value)| *value == name)
            .collect();
        let [(index, _)] = matches.as_slice() else {
            return Err(DeliveryFailure::Blocked(format!(
                "CHECK-IN header {name:?} is missing or duplicated"
            )));
        };
        indices.insert(name.clone(), *index);
    }
    Ok(indices)
}

fn team_row<'a>(
    rows: &'a [Vec<String>],
    number: &str,
    number_index: usize,
) -> Result<(usize, &'a [String]), DeliveryFailure> {
    let matches: Vec<_> = rows
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, row)| {
            row.get(number_index)
                .is_some_and(|value| value.trim() == number)
        })
        .collect();
    let [(index, row)] = matches.as_slice() else {
        return Err(DeliveryFailure::Blocked(format!(
            "CHECK-IN number {number} is missing or duplicated"
        )));
    };
    Ok((index + 1, row))
}

fn value(row: &[String], index: usize) -> &str {
    row.get(index).map(String::as_str).unwrap_or("")
}

fn observed_projection(
    row: &[String],
    indices: &HashMap<String, usize>,
    mapping: &ColumnMapping,
) -> CheckinProjection {
    CheckinProjection {
        status: value(row, indices[&mapping.registration_status]).to_owned(),
        comment: value(row, indices[&mapping.registration_comment]).to_owned(),
        materials: mapping
            .material_columns
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    match value(row, indices[name]) {
                        "" => "FALSE".to_owned(),
                        raw => raw.to_owned(),
                    },
                )
            })
            .collect(),
        metadata: mapping
            .last_updated
            .as_ref()
            .zip(mapping.by_whom.as_ref())
            .map(|(updated, author)| {
                (
                    value(row, indices[updated]).to_owned(),
                    value(row, indices[author]).to_owned(),
                )
            }),
    }
}

pub(crate) fn find_projection(
    rows: &[Vec<String>],
    mapping: &ColumnMapping,
    number: &str,
) -> Result<CheckinProjection, DeliveryFailure> {
    let indices = headers(rows, mapping)?;
    let (_, row) = team_row(rows, number, indices[&mapping.number])?;
    Ok(observed_projection(row, &indices, mapping))
}

fn column_label(mut index: usize) -> String {
    let mut label = String::new();
    index += 1;
    while index > 0 {
        index -= 1;
        label.insert(0, (b'A' + (index % 26) as u8) as char);
        index /= 26;
    }
    label
}

fn prepare_cells(
    title: &str,
    rows: &[Vec<String>],
    mapping: &ColumnMapping,
    number: &str,
    previous: Option<&CheckinProjection>,
    desired: &CheckinProjection,
) -> Result<Vec<(String, serde_json::Value)>, DeliveryFailure> {
    let indices = headers(rows, mapping)?;
    let (row_no, row) = team_row(rows, number, indices[&mapping.number])?;
    let observed = observed_projection(row, &indices, mapping);
    if observed == *desired {
        return Ok(Vec::new());
    }
    let baseline = previous.cloned().unwrap_or(CheckinProjection {
        status: String::new(),
        comment: String::new(),
        materials: mapping
            .material_columns
            .iter()
            .map(|name| (name.clone(), "FALSE".into()))
            .collect(),
        metadata: observed
            .metadata
            .clone()
            .filter(|(time, author)| !time.is_empty() && author == "initial"),
    });
    if observed != baseline {
        return Err(DeliveryFailure::ExternalEdit(observed));
    }
    let prefix = format!("'{}'!", title.replace('\'', "''"));
    let mut cells = Vec::new();
    let mut add = |name: &str, value: serde_json::Value| {
        cells.push((
            format!("{prefix}{}{row_no}", column_label(indices[name])),
            value,
        ));
    };
    if observed.status != desired.status {
        add(
            &mapping.registration_status,
            serde_json::json!(desired.status),
        );
    }
    if observed.comment != desired.comment {
        add(
            &mapping.registration_comment,
            serde_json::json!(desired.comment),
        );
    }
    for (name, received) in &desired.materials {
        if observed
            .materials
            .iter()
            .find(|(column, _)| column == name)
            .map(|(_, value)| value)
            != Some(received)
        {
            add(name, serde_json::json!(received == "TRUE"));
        }
    }
    if let (Some((updated, author)), Some(updated_column), Some(author_column)) =
        (&desired.metadata, &mapping.last_updated, &mapping.by_whom)
        && observed.metadata.as_ref() != Some(&(updated.clone(), author.clone()))
    {
        add(updated_column, serde_json::json!(updated));
        add(author_column, serde_json::json!(author));
    }
    Ok(cells)
}

async fn claim(pool: &PgPool, spreadsheet_id: Option<&str>) -> Result<Option<OutboxItem>, String> {
    let claimed = sqlx::query(
        "UPDATE sheets_outbox SET state = 'inflight', lease_until = now() + interval '2 minutes', \
         updated_at = now() WHERE id = ( \
           SELECT o.id FROM sheets_outbox o JOIN checkin_bindings b ON b.contest_id = o.contest_id WHERE \
           ($1::text IS NULL OR b.spreadsheet_id = $1) AND ((o.state = 'pending' AND o.next_attempt_at <= now()) OR \
           (o.state = 'inflight' AND o.lease_until <= now())) \
           ORDER BY o.next_attempt_at, o.created_at FOR UPDATE OF o SKIP LOCKED LIMIT 1 \
         ) RETURNING id",
    )
    .bind(spreadsheet_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| e.to_string())?;
    let Some(claimed) = claimed else {
        return Ok(None);
    };
    let id: Uuid = claimed.get("id");
    load_item(pool, id).await.map(Some)
}

async fn load_item(pool: &PgPool, id: Uuid) -> Result<OutboxItem, String> {
    let row = sqlx::query(
        "SELECT o.contest_id, o.team_id, o.desired_version, o.attempts, \
         o.last_delivered_projection, o.approved_observed_projection, b.spreadsheet_id, b.spreadsheet_url, b.sheet_gid, \
         b.column_mapping, c.name AS contest_name, t.number \
         FROM sheets_outbox o \
         JOIN checkin_bindings b ON b.contest_id = o.contest_id \
         JOIN contests c ON c.id = o.contest_id \
         JOIN teams t ON t.id = o.team_id WHERE o.id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mapping: serde_json::Value = row.get("column_mapping");
    let previous: Option<serde_json::Value> = row.get("last_delivered_projection");
    let approved_observed: Option<serde_json::Value> = row.get("approved_observed_projection");
    let config = ImportConfig {
        contest_id: row.get("contest_id"),
        contest_name: row.get("contest_name"),
        spreadsheet_url: row.get("spreadsheet_url"),
        sheet_gid: row.get("sheet_gid"),
        source_sheet_gid: None,
        columns: serde_json::from_value(mapping).map_err(|e| e.to_string())?,
    };
    Ok(OutboxItem {
        id,
        team_id: row.get("team_id"),
        desired_version: row.get("desired_version"),
        attempts: row.get("attempts"),
        config,
        spreadsheet_id: row.get("spreadsheet_id"),
        number: row.get("number"),
        previous: previous
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| e.to_string())?,
        approved_observed: approved_observed
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| e.to_string())?,
    })
}

pub(crate) async fn current_projection(
    pool: &PgPool,
    outbox_id: Uuid,
) -> Result<CheckinProjection, String> {
    let item = load_item(pool, outbox_id).await?;
    desired_projection(pool, &item).await
}

pub(crate) async fn read_observed(
    pool: &PgPool,
    outbox_id: Uuid,
    allowed_id: &str,
    credential_path: &str,
) -> Result<CheckinProjection, String> {
    let item = load_item(pool, outbox_id).await?;
    let (_, rows) = sheets::read_checkin_tab(&item.config, allowed_id, credential_path).await?;
    find_projection(&rows, &item.config.columns, &item.number)
        .map_err(|failure| format!("CHECK-IN row cannot be observed: {failure:?}"))
}

async fn desired_projection(pool: &PgPool, item: &OutboxItem) -> Result<CheckinProjection, String> {
    let display_offset = crate::display_time::current(pool)
        .await
        .map_err(|e| e.to_string())?;
    let registration = sqlx::query("SELECT r.id, r.free_comment, to_char(r.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_label, CASE WHEN r.last_changed_by_kind = 'registrar' THEN i.display_name || '#' || i.public_code ELSE 'admin:' || a.username END AS author FROM registrations r LEFT JOIN registrar_installations i ON r.last_changed_by_kind = 'registrar' AND i.id = r.last_changed_by_id LEFT JOIN admin_accounts a ON r.last_changed_by_kind = 'admin' AND a.id = r.last_changed_by_id WHERE r.team_id = $1")
        .bind(item.team_id)
        .fetch_one(pool)
        .await
        .map_err(|error| error.to_string())?;
    let registration_id: Uuid = registration.get("id");
    let free_comment: String = registration.get("free_comment");
    let rows = sqlx::query(
        "SELECT slot_no, kind, original_name_snapshot, absence_reason_text, \
         replacement_reason_text, replacement_name, replacement_surname \
         FROM participant_changes WHERE registration_id = $1 AND active ORDER BY slot_no",
    )
    .bind(registration_id)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;
    let mut changes = Vec::with_capacity(rows.len());
    for row in rows {
        let kind: String = row.get("kind");
        changes.push(RecordedChange {
            slot_no: row.get("slot_no"),
            kind: ChangeKind::from_db(&kind)?,
            original_name_snapshot: row.get("original_name_snapshot"),
            absence_reason_text: row.get("absence_reason_text"),
            replacement_reason_text: row.get("replacement_reason_text"),
            replacement_name: row.get("replacement_name"),
            replacement_surname: row.get("replacement_surname"),
        });
    }
    let received_rows = sqlx::query("SELECT mt.key FROM registration_materials rm JOIN material_types mt ON mt.id = rm.material_type_id WHERE rm.registration_id = $1 AND rm.received")
        .bind(registration_id)
        .fetch_all(pool)
        .await
        .map_err(|error| error.to_string())?;
    let received: std::collections::HashSet<String> = received_rows
        .into_iter()
        .map(|row| row.get("key"))
        .collect();
    Ok(CheckinProjection {
        status: registration_status(&changes, &free_comment).to_owned(),
        comment: registration_comment(&changes, &free_comment),
        materials: item
            .config
            .columns
            .material_columns
            .iter()
            .map(|name| {
                (
                    name.clone(),
                    if received.contains(name) {
                        "TRUE"
                    } else {
                        "FALSE"
                    }
                    .into(),
                )
            })
            .collect(),
        metadata: item
            .config
            .columns
            .last_updated
            .as_ref()
            .zip(item.config.columns.by_whom.as_ref())
            .map(|_| {
                Ok::<_, String>((
                    crate::display_time::format_iso(
                        &registration.get::<String, _>("updated_label"),
                        display_offset,
                    )?,
                    registration
                        .get::<Option<String>, _>("author")
                        .unwrap_or_else(|| "unknown".into()),
                ))
            })
            .transpose()?,
    })
}

#[cfg(test)]
async fn process_one(pool: &PgPool, sink: &impl CheckinSink) -> Result<bool, String> {
    process_one_for_sheet(pool, sink, None).await
}

async fn process_one_for_sheet(
    pool: &PgPool,
    sink: &impl CheckinSink,
    spreadsheet_id: Option<&str>,
) -> Result<bool, String> {
    let Some(item) = claim(pool, spreadsheet_id).await? else {
        return Ok(false);
    };
    let desired = desired_projection(pool, &item).await?;
    match sink.deliver(&item, &desired).await {
        Ok(()) => {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            let updated = sqlx::query(
                "UPDATE sheets_outbox SET delivered_version = $2, \
                 state = CASE WHEN desired_version = $2 THEN 'delivered' ELSE 'pending' END, \
                 next_attempt_at = CASE WHEN desired_version = $2 THEN next_attempt_at ELSE now() END, \
                 lease_until = NULL, last_error = NULL, approved_observed_projection = NULL, last_delivered_projection = $3, \
                 last_delivered_at = now(), updated_at = now() WHERE id = $1 AND (delivered_version < $2 OR approved_observed_projection IS NOT NULL) \
                 AND state IN ('inflight', 'pending')",
            )
            .bind(item.id)
            .bind(item.desired_version)
            .bind(serde_json::to_value(desired).map_err(|e| e.to_string())?)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            if updated.rows_affected() == 1 {
                change_feed::append_sheet(
                    &mut tx,
                    item.config.contest_id,
                    item.team_id,
                    item.desired_version,
                    "delivered",
                )
                .await?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        Err(DeliveryFailure::Retry(message)) => {
            let delay = 2_i32
                .saturating_pow((item.attempts + 1).min(8) as u32)
                .min(300);
            sqlx::query(
                "UPDATE sheets_outbox SET state = 'pending', lease_until = NULL, \
                 attempts = attempts + 1, next_attempt_at = now() + ($2 * interval '1 second'), \
                 last_error = $3, updated_at = now() WHERE id = $1 \
                 AND desired_version = $4 AND state = 'inflight'",
            )
            .bind(item.id)
            .bind(delay)
            .bind(message)
            .bind(item.desired_version)
            .execute(pool)
            .await
            .map_err(|e| e.to_string())?;
        }
        Err(DeliveryFailure::Blocked(message)) => {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            let updated = sqlx::query(
                "UPDATE sheets_outbox SET state = 'blocked', lease_until = NULL, \
                 last_error = $2, updated_at = now() WHERE id = $1 \
                 AND desired_version = $3 AND state = 'inflight'",
            )
            .bind(item.id)
            .bind(message)
            .bind(item.desired_version)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            if updated.rows_affected() == 1 {
                change_feed::append_sheet(
                    &mut tx,
                    item.config.contest_id,
                    item.team_id,
                    item.desired_version,
                    "blocked",
                )
                .await?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        Err(DeliveryFailure::ExternalEdit(observed)) => {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            let current = sqlx::query(
                "SELECT desired_version, state FROM sheets_outbox WHERE id = $1 FOR UPDATE",
            )
            .bind(item.id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            if current.get::<i64, _>("desired_version") != item.desired_version
                || current.get::<String, _>("state") != "inflight"
            {
                return Ok(true);
            }
            let conflict_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO sheets_conflicts \
                 (id, outbox_id, kind, previous_projection, observed_projection, desired_projection) \
                 VALUES ($1, $2, 'checkin_external', $3, $4, $5)",
            )
            .bind(conflict_id)
            .bind(item.id)
            .bind(item.previous.as_ref().map(serde_json::to_value).transpose().map_err(|e| e.to_string())?)
            .bind(serde_json::to_value(observed).map_err(|e| e.to_string())?)
            .bind(serde_json::to_value(desired).map_err(|e| e.to_string())?)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            sqlx::query(
                "UPDATE sheets_outbox SET state = 'blocked', lease_until = NULL, \
                 conflict_id = $2, approved_observed_projection = NULL, last_error = 'CHECK-IN output changed outside backend', \
                 updated_at = now() WHERE id = $1",
            )
            .bind(item.id)
            .bind(conflict_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
            change_feed::append_sheet(
                &mut tx,
                item.config.contest_id,
                item.team_id,
                item.desired_version,
                "blocked",
            )
            .await?;
            tx.commit().await.map_err(|e| e.to_string())?;
        }
    }
    Ok(true)
}

pub async fn process_one_google(
    pool: &PgPool,
    allowed_id: &str,
    credential_path: &str,
) -> Result<bool, String> {
    process_one_for_sheet(
        pool,
        &GoogleSink {
            allowed_id,
            credential_path,
        },
        Some(allowed_id),
    )
    .await
}

/// Observe already delivered rows too: a manual edit must become visible even
/// when no new registration operation happens on that team.
pub async fn poll_external_once(
    pool: &PgPool,
    allowed_id: &str,
    credential_path: &str,
) -> Result<usize, String> {
    let poll_started_us: i64 =
        sqlx::query_scalar("SELECT (extract(epoch from clock_timestamp()) * 1000000)::bigint")
            .fetch_one(pool)
            .await
            .map_err(|e| e.to_string())?;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT o.id FROM sheets_outbox o JOIN checkin_bindings b ON b.contest_id = o.contest_id WHERE b.spreadsheet_id = $1 AND o.state = 'delivered' AND o.last_delivered_projection IS NOT NULL ORDER BY o.contest_id, o.id")
        .bind(allowed_id).fetch_all(pool).await.map_err(|e| e.to_string())?;
    let mut rows_by_contest: HashMap<Uuid, Vec<Vec<String>>> = HashMap::new();
    let mut detected = 0;
    for id in ids {
        let item = load_item(pool, id).await?;
        if let std::collections::hash_map::Entry::Vacant(entry) =
            rows_by_contest.entry(item.config.contest_id)
        {
            let (_, rows) =
                sheets::read_checkin_tab(&item.config, allowed_id, credential_path).await?;
            entry.insert(rows);
        }
        let rows = &rows_by_contest[&item.config.contest_id];
        let observed = match find_projection(rows, &item.config.columns, &item.number) {
            Ok(value) => value,
            Err(error) => {
                let message = match error {
                    DeliveryFailure::Blocked(message) => message,
                    other => format!("CHECK-IN row cannot be observed: {other:?}"),
                };
                let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
                let updated = sqlx::query("UPDATE sheets_outbox SET state = 'blocked', last_error = $2, updated_at = now() WHERE id = $1 AND state = 'delivered' AND desired_version = $3 AND delivered_version = $3 AND last_delivered_projection = $4 AND (extract(epoch from last_delivered_at) * 1000000)::bigint < $5")
                    .bind(item.id).bind(message).bind(item.desired_version)
                    .bind(serde_json::to_value(item.previous.as_ref()).map_err(|e| e.to_string())?)
                    .bind(poll_started_us).execute(&mut *tx).await.map_err(|e| e.to_string())?;
                if updated.rows_affected() == 1 {
                    change_feed::append_sheet(
                        &mut tx,
                        item.config.contest_id,
                        item.team_id,
                        item.desired_version,
                        "blocked",
                    )
                    .await?;
                    detected += 1;
                }
                tx.commit().await.map_err(|e| e.to_string())?;
                continue;
            }
        };
        if item.previous.as_ref() == Some(&observed) {
            continue;
        }
        let Some(previous) = item.previous.as_ref() else {
            continue;
        };
        let desired = current_projection(pool, item.id).await?;
        let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
        let current = sqlx::query("SELECT state, desired_version, delivered_version, last_delivered_projection, (extract(epoch from last_delivered_at) * 1000000)::bigint AS last_delivered_us FROM sheets_outbox WHERE id = $1 FOR UPDATE")
            .bind(item.id).fetch_one(&mut *tx).await.map_err(|e| e.to_string())?;
        let still_previous: Option<CheckinProjection> = current
            .get::<Option<serde_json::Value>, _>("last_delivered_projection")
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| e.to_string())?;
        if current.get::<String, _>("state") != "delivered"
            || current.get::<i64, _>("desired_version") != item.desired_version
            || current.get::<i64, _>("delivered_version") != item.desired_version
            || still_previous.as_ref() != Some(previous)
            || current
                .get::<Option<i64>, _>("last_delivered_us")
                .is_some_and(|time| time >= poll_started_us)
        {
            continue;
        }
        let conflict_id = Uuid::new_v4();
        sqlx::query("INSERT INTO sheets_conflicts (id, outbox_id, kind, previous_projection, observed_projection, desired_projection) VALUES ($1,$2,'checkin_external',$3,$4,$5)")
            .bind(conflict_id).bind(item.id)
            .bind(serde_json::to_value(previous).map_err(|e| e.to_string())?)
            .bind(serde_json::to_value(&observed).map_err(|e| e.to_string())?)
            .bind(serde_json::to_value(desired).map_err(|e| e.to_string())?)
            .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        sqlx::query("UPDATE sheets_outbox SET state = 'blocked', conflict_id = $2, approved_observed_projection = NULL, last_error = 'CHECK-IN output changed outside backend', lease_until = NULL, updated_at = now() WHERE id = $1")
            .bind(item.id).bind(conflict_id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
        change_feed::append_sheet(
            &mut tx,
            item.config.contest_id,
            item.team_id,
            item.desired_version,
            "blocked",
        )
        .await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        detected += 1;
    }
    Ok(detected)
}

pub async fn run_worker(pool: PgPool, allowed_id: String, credential_path: String) {
    let base_poll_interval =
        checkin_poll_interval(std::env::var("SHEETS_CHECKIN_POLL_SECONDS").ok().as_deref());
    let mut poll_interval = base_poll_interval;
    let mut last_poll = Instant::now() - base_poll_interval;
    loop {
        if process_one_google(&pool, &allowed_id, &credential_path)
            .await
            .is_err()
        {
            crate::ops_logging::event("error", "checkin_outbox", "delivery_failed");
        }
        if last_poll.elapsed() >= poll_interval {
            let failed = match poll_external_once(&pool, &allowed_id, &credential_path).await {
                Ok(_) => false,
                Err(_) => {
                    crate::ops_logging::event("error", "checkin_outbox", "poll_failed");
                    true
                }
            };
            poll_interval = next_poll_interval(poll_interval, base_poll_interval, failed);
            last_poll = Instant::now();
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

fn checkin_poll_interval(raw: Option<&str>) -> Duration {
    Duration::from_secs(
        raw.and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(60)
            .clamp(15, 600),
    )
}

fn next_poll_interval(current: Duration, base: Duration, failed: bool) -> Duration {
    if failed {
        Duration::from_secs(current.as_secs().saturating_mul(2).min(600))
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_poll_interval_is_bounded_and_recovers_after_success() {
        assert_eq!(checkin_poll_interval(None), Duration::from_secs(60));
        assert_eq!(checkin_poll_interval(Some("1")), Duration::from_secs(15));
        assert_eq!(checkin_poll_interval(Some("900")), Duration::from_secs(600));
        let base = checkin_poll_interval(Some("30"));
        let failed = next_poll_interval(base, base, true);
        assert_eq!(failed, Duration::from_secs(60));
        assert_eq!(next_poll_interval(failed, base, false), base);
        assert_eq!(
            next_poll_interval(Duration::from_secs(600), base, true),
            Duration::from_secs(600)
        );
    }

    struct VersionBumpSink {
        pool: PgPool,
    }

    impl CheckinSink for VersionBumpSink {
        async fn deliver(
            &self,
            item: &OutboxItem,
            _: &CheckinProjection,
        ) -> Result<(), DeliveryFailure> {
            sqlx::query(
                "UPDATE sheets_outbox SET desired_version = 2, state = 'pending' WHERE id = $1",
            )
            .bind(item.id)
            .execute(&self.pool)
            .await
            .unwrap();
            Ok(())
        }
    }

    struct BlockedSink;

    impl CheckinSink for BlockedSink {
        async fn deliver(
            &self,
            _: &OutboxItem,
            _: &CheckinProjection,
        ) -> Result<(), DeliveryFailure> {
            Err(DeliveryFailure::Blocked("test projection blocked".into()))
        }
    }

    fn mapping() -> ColumnMapping {
        ColumnMapping {
            number: "Number".into(),
            univ: "Univ".into(),
            team: "Team".into(),
            con1: "Con1".into(),
            con2: "Con2".into(),
            con3: "Con3".into(),
            organizer_comment: Some("Comment".into()),
            registration_status: "STATUS".into(),
            registration_comment: "REG_COMMENT".into(),
            last_updated: None,
            by_whom: None,
            material_columns: vec!["TRD".into()],
        }
    }

    #[test]
    fn initial_row_metadata_is_replaced_with_server_author_on_delivery() {
        let mut mapping = mapping();
        mapping.last_updated = Some("Last updated".into());
        mapping.by_whom = Some("By whom".into());
        let rows = vec![
            vec![
                "Number",
                "STATUS",
                "REG_COMMENT",
                "TRD",
                "Last updated",
                "By whom",
            ],
            vec!["007", "", "", "FALSE", "2026-11-28T10:00:00Z", "initial"],
        ]
        .into_iter()
        .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
        let desired = CheckinProjection {
            status: "REGISTRED".into(),
            comment: String::new(),
            materials: vec![("TRD".into(), "FALSE".into())],
            metadata: Some(("2026-11-28T10:05:00Z".into(), "Alex#0042".into())),
        };
        let cells = prepare_cells("check-in", &rows, &mapping, "007", None, &desired).unwrap();
        assert!(cells.contains(&(
            "'check-in'!E2".into(),
            serde_json::json!("2026-11-28T10:05:00Z")
        )));
        assert!(cells.contains(&("'check-in'!F2".into(), serde_json::json!("Alex#0042"))));
    }

    #[test]
    fn writes_only_mapped_output_cells_after_row_sort() {
        let rows = vec![
            vec!["Number", "Comment", "STATUS", "REG_COMMENT", "TRD"],
            vec!["058", "Keep this", "", "", "FALSE"],
            vec!["007", "Bring consent", "", "", "FALSE"],
        ]
        .into_iter()
        .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
        let desired = CheckinProjection {
            status: "REGISTRED".into(),
            comment: String::new(),
            materials: vec![("TRD".into(), "FALSE".into())],
            metadata: None,
        };
        let cells = prepare_cells("Sheet1", &rows, &mapping(), "007", None, &desired).unwrap();
        assert_eq!(
            cells,
            vec![("'Sheet1'!C3".into(), serde_json::json!("REGISTRED"))]
        );
    }

    #[test]
    fn writes_comment_and_checkbox_only_when_they_change() {
        let rows = vec![
            vec!["Number", "STATUS", "REG_COMMENT", "TRD"],
            vec!["007", "REG WITH COMM", "", "FALSE"],
        ]
        .into_iter()
        .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
        let previous = CheckinProjection {
            status: "REG WITH COMM".into(),
            comment: String::new(),
            materials: vec![("TRD".into(), "FALSE".into())],
            metadata: None,
        };
        let desired = CheckinProjection {
            status: "REG WITH COMM".into(),
            comment: "Volunteer note".into(),
            materials: vec![("TRD".into(), "TRUE".into())],
            metadata: None,
        };
        let cells = prepare_cells(
            "Sheet1",
            &rows,
            &mapping(),
            "007",
            Some(&previous),
            &desired,
        )
        .unwrap();
        assert_eq!(
            cells,
            vec![
                ("'Sheet1'!C2".into(), serde_json::json!("Volunteer note")),
                ("'Sheet1'!D2".into(), serde_json::json!(true)),
            ]
        );
    }

    #[test]
    fn manual_output_edit_blocks_delivery() {
        let rows = vec![
            vec!["Number", "STATUS", "REG_COMMENT"],
            vec!["007", "ERROR", "Manual note"],
        ]
        .into_iter()
        .map(|row| row.into_iter().map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
        let mut mapping = mapping();
        mapping.material_columns.clear();
        let desired = CheckinProjection {
            status: "REGISTRED".into(),
            comment: String::new(),
            materials: vec![],
            metadata: None,
        };
        assert!(matches!(
            prepare_cells("Sheet1", &rows, &mapping, "007", None, &desired),
            Err(DeliveryFailure::ExternalEdit(_))
        ));
    }

    #[tokio::test]
    #[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn edit_during_delivery_retains_the_delivered_baseline_and_pending_new_version() {
        let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL must be set");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect(&url)
            .await
            .unwrap();
        let database_name: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(database_name.ends_with("_test"));
        crate::migrate(&pool).await.unwrap();
        let contest_id = Uuid::new_v4();
        let team_id = Uuid::new_v4();
        let registration_id = Uuid::new_v4();
        let outbox_id = Uuid::new_v4();
        sqlx::query("INSERT INTO contests (id, name) VALUES ($1, 'Outbox version race test')")
            .bind(contest_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO teams (id, contest_id, number, source_revision) VALUES ($1, $2, '072', 1)",
        )
        .bind(team_id)
        .bind(contest_id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO checkin_bindings (contest_id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1, $2, 0, $3, $4)")
            .bind(contest_id).bind(format!("TEST_{}", contest_id.simple()))
            .bind("https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0")
            .bind(serde_json::to_value(mapping()).unwrap())
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO registrations (id, team_id, source_revision_at_registration, created_by_kind, created_by_id, last_changed_by_kind, last_changed_by_id) VALUES ($1,$2,1,'registrar',$3,'registrar',$3)")
            .bind(registration_id).bind(team_id).bind(Uuid::new_v4())
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO sheets_outbox (id, contest_id, team_id, desired_version) VALUES ($1,$2,$3,1)")
            .bind(outbox_id).bind(contest_id).bind(team_id).execute(&pool).await.unwrap();
        assert!(
            process_one(&pool, &VersionBumpSink { pool: pool.clone() })
                .await
                .unwrap()
        );
        let row = sqlx::query("SELECT state, desired_version, delivered_version, last_delivered_projection, last_delivered_at IS NOT NULL AS delivered_at_recorded FROM sheets_outbox WHERE id = $1")
            .bind(outbox_id).fetch_one(&pool).await.unwrap();
        assert_eq!(row.get::<String, _>("state"), "pending");
        assert_eq!(row.get::<i64, _>("desired_version"), 2);
        assert_eq!(row.get::<i64, _>("delivered_version"), 1);
        assert!(row.get::<bool, _>("delivered_at_recorded"));
        let projection: CheckinProjection =
            serde_json::from_value(row.get("last_delivered_projection")).unwrap();
        assert_eq!(projection.status, "REGISTRED");
        assert!(process_one(&pool, &BlockedSink).await.unwrap());
        let blocked_state: String =
            sqlx::query_scalar("SELECT state FROM sheets_outbox WHERE id = $1")
                .bind(outbox_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(blocked_state, "blocked");
        let events = crate::change_feed::page(&pool, contest_id, 0, 10)
            .await
            .unwrap()
            .events;
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, "sheets.delivery");
        assert_eq!(events[0].outcome, "delivered");
        assert_eq!(events[0].registration_version, Some(1));
        assert_eq!(events[0].operation_id, None);
        assert_eq!(events[1].kind, "sheets.delivery");
        assert_eq!(events[1].outcome, "blocked");
        assert_eq!(events[1].registration_version, Some(2));
        sqlx::query("DELETE FROM change_events WHERE contest_id = $1")
            .bind(contest_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM sheets_outbox WHERE id = $1")
            .bind(outbox_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM registrations WHERE id = $1")
            .bind(registration_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM teams WHERE id = $1")
            .bind(team_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM checkin_bindings WHERE contest_id = $1")
            .bind(contest_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM contests WHERE id = $1")
            .bind(contest_id)
            .execute(&pool)
            .await
            .unwrap();
    }
}
