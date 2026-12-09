//! Retryable delivery of immutable BADGES rows. Request ID is the external key.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::sheets;

#[derive(Clone, Deserialize)]
struct Mapping {
    request_id: String,
    category: String,
    number: String,
    name: String,
    surname: String,
    univ: String,
    team: String,
    status: String,
    source: String,
    created_by: String,
    contest: String,
    #[serde(default)]
    last_updated: Option<String>,
    #[serde(default)]
    by_whom: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Printable {
    id: Uuid,
    category: String,
    number: String,
    name: String,
    surname: String,
    univ: String,
    team: String,
    source: String,
    created_by: String,
    contest: String,
    metadata: Option<(String, String)>,
}

struct Item {
    outbox_id: Uuid,
    attempts: i32,
    desired_version: i64,
    last_delivered_status: Option<String>,
    status: String,
    spreadsheet_id: String,
    gid: i64,
    mapping: Mapping,
    printable: Printable,
}

enum Delivery {
    Existing,
    Append(Vec<String>),
    UpdateStatus { row: usize, column: usize },
}

#[derive(Debug)]
enum Failure {
    Retry(String),
    Blocked(String),
}

fn mapped_headers(mapping: &Mapping) -> Vec<&str> {
    let mut headers: Vec<&str> = vec![
        &mapping.request_id,
        &mapping.category,
        &mapping.number,
        &mapping.name,
        &mapping.surname,
        &mapping.univ,
        &mapping.team,
        &mapping.status,
        &mapping.source,
        &mapping.created_by,
        &mapping.contest,
    ];
    headers.extend(mapping.last_updated.iter().map(String::as_str));
    headers.extend(mapping.by_whom.iter().map(String::as_str));
    headers
}

fn row_value(row: &[String], index: usize) -> &str {
    row.get(index).map(String::as_str).unwrap_or("")
}

fn indexes(headers: &[String], mapping: &Mapping) -> Result<HashMap<String, usize>, Failure> {
    let mut result = HashMap::new();
    for name in mapped_headers(mapping) {
        let positions: Vec<_> = headers
            .iter()
            .enumerate()
            .filter(|(_, h)| *h == name)
            .map(|(i, _)| i)
            .collect();
        let [position] = positions.as_slice() else {
            return Err(Failure::Blocked(format!(
                "BADGES header {name:?} is missing or duplicated"
            )));
        };
        if result.insert(name.to_owned(), *position).is_some() {
            return Err(Failure::Blocked("BADGES mapping repeats a header".into()));
        }
    }
    Ok(result)
}

fn prepare(
    rows: &[Vec<String>],
    mapping: &Mapping,
    printable: &Printable,
    desired_status: &str,
    last_delivered_status: Option<&str>,
) -> Result<Delivery, Failure> {
    prepare_with_write(
        rows,
        mapping,
        printable,
        desired_status,
        last_delivered_status,
        false,
    )
}

fn prepare_with_write(
    rows: &[Vec<String>],
    mapping: &Mapping,
    printable: &Printable,
    desired_status: &str,
    last_delivered_status: Option<&str>,
    wrote_in_this_attempt: bool,
) -> Result<Delivery, Failure> {
    let headers = rows
        .first()
        .ok_or_else(|| Failure::Blocked("BADGES header row is missing".into()))?;
    let positions = indexes(headers, mapping)?;
    let id_column = positions[&mapping.request_id];
    let matches: Vec<_> = rows
        .iter()
        .skip(1)
        .enumerate()
        .filter(|(_, row)| row_value(row, id_column) == printable.id.to_string())
        .collect();
    if matches.len() > 1 {
        return Err(Failure::Blocked(format!(
            "BADGES Request ID {} is duplicated",
            printable.id
        )));
    }
    if let Some((row_index, row)) = matches.first() {
        let expected = [
            (&mapping.category, &printable.category),
            (&mapping.number, &printable.number),
            (&mapping.name, &printable.name),
            (&mapping.surname, &printable.surname),
            (&mapping.univ, &printable.univ),
            (&mapping.team, &printable.team),
            (&mapping.source, &printable.source),
            (&mapping.created_by, &printable.created_by),
            (&mapping.contest, &printable.contest),
        ];
        if expected
            .iter()
            .any(|(name, value)| row_value(row, positions[*name]) != value.as_str())
        {
            return Err(Failure::Blocked(format!(
                "BADGES Request ID {} has different printable fields",
                printable.id
            )));
        }
        let status = row_value(row, positions[&mapping.status]);
        if !crate::badge_sheet_migration::TARGET_STATUSES.contains(&status) {
            return Err(Failure::Blocked(format!(
                "BADGES Request ID {} has invalid Status",
                printable.id
            )));
        }
        let metadata_matches = printable.metadata.as_ref().is_none_or(|(time, author)| {
            mapping
                .last_updated
                .as_ref()
                .zip(mapping.by_whom.as_ref())
                .is_some_and(|(time_header, author_header)| {
                    row_value(row, positions[time_header]) == time
                        && row_value(row, positions[author_header]) == author
                })
        });
        if status == desired_status {
            if !metadata_matches {
                if wrote_in_this_attempt {
                    return Ok(Delivery::UpdateStatus {
                        row: row_index + 2,
                        column: positions[&mapping.status],
                    });
                }
                return Err(Failure::Blocked(format!(
                    "BADGES Request ID {} has Status changed or unconfirmed metadata",
                    printable.id
                )));
            }
            if !wrote_in_this_attempt
                && last_delivered_status.is_some_and(|previous| previous != desired_status)
            {
                return Err(Failure::Blocked(format!(
                    "BADGES Request ID {} has Status changed to the pending action before this worker wrote it; delivery is uncertain",
                    printable.id
                )));
            }
            return Ok(Delivery::Existing);
        }
        if last_delivered_status != Some(status)
            && !(last_delivered_status.is_none()
                && status == "Pending"
                && desired_status == "Cancelled")
        {
            return Err(Failure::Blocked(format!(
                "BADGES Request ID {} has a human-edited Status {status:?}",
                printable.id
            )));
        }
        return Ok(Delivery::UpdateStatus {
            row: row_index + 2,
            column: positions[&mapping.status],
        });
    }
    if let Some((index, _)) = rows
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, row)| row_value(row, id_column).is_empty())
    {
        return Err(Failure::Blocked(format!(
            "BADGES row {} has no Request ID; append table boundary is ambiguous",
            index + 1
        )));
    }
    let max_index = *positions.values().max().expect("nonempty mapping");
    let mut row = vec![String::new(); max_index + 1];
    for (name, value) in [
        (&mapping.request_id, printable.id.to_string()),
        (&mapping.category, printable.category.clone()),
        (&mapping.number, printable.number.clone()),
        (&mapping.name, printable.name.clone()),
        (&mapping.surname, printable.surname.clone()),
        (&mapping.univ, printable.univ.clone()),
        (&mapping.team, printable.team.clone()),
        (&mapping.status, desired_status.into()),
        (&mapping.source, printable.source.clone()),
        (&mapping.created_by, printable.created_by.clone()),
        (&mapping.contest, printable.contest.clone()),
    ] {
        row[positions[name]] = value;
    }
    if let (Some((time, author)), Some(time_header), Some(author_header)) =
        (&printable.metadata, &mapping.last_updated, &mapping.by_whom)
    {
        row[positions[time_header]] = time.clone();
        row[positions[author_header]] = author.clone();
    }
    Ok(Delivery::Append(row))
}

#[derive(Debug, PartialEq, Eq)]
enum Observation {
    Unchanged,
    Manual,
    Blocked,
}

fn classify_observation(
    sheet_status: &str,
    observed_status: Option<&str>,
    desired_status: &str,
    delivered_status: Option<&str>,
    has_pending_intent: bool,
) -> Observation {
    if has_pending_intent {
        // A matching target might be a manual edit, not this worker's write.
        // The inflight worker verifies its own attempt separately.
        if Some(sheet_status) == observed_status && Some(sheet_status) == delivered_status {
            Observation::Unchanged
        } else if observed_status.is_none()
            && delivered_status.is_none()
            && sheet_status == desired_status
        {
            // Initial append may have succeeded before the response was lost.
            Observation::Unchanged
        } else {
            Observation::Blocked
        }
    } else if Some(sheet_status) == observed_status {
        Observation::Unchanged
    } else {
        Observation::Manual
    }
}

fn metadata_repair_allowed(
    sheet_status: &str,
    intended_status: &str,
    observed_status: Option<&str>,
    state: &str,
    desired_version: i64,
    delivered_version: i64,
) -> bool {
    state == "delivered"
        && desired_version == delivered_version
        && Some(sheet_status) == observed_status
        && sheet_status == intended_status
}

async fn observe_one(
    pool: &PgPool,
    request_id: Uuid,
    sheet_id: Uuid,
    sheet_status: &str,
) -> Result<(), String> {
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let current = sqlx::query("SELECT r.status, r.observed_status, r.version, o.desired_status, o.last_delivered_status, o.desired_version, o.delivered_version, o.state FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.id = $1 AND r.badge_sheet_id = $2 FOR UPDATE OF r, o")
        .bind(request_id).bind(sheet_id).fetch_optional(&mut *tx).await.map_err(|e| e.to_string())?;
    let Some(row) = current else {
        return Ok(());
    };
    let desired: String = row.get("desired_status");
    let observed: Option<String> = row.get("observed_status");
    let last_delivered: Option<String> = row.get("last_delivered_status");
    let version: i64 = row.get("version");
    let desired_version: i64 = row.get("desired_version");
    let delivered_version: i64 = row.get("delivered_version");
    let state: String = row.get("state");
    if state == "inflight" || (state == "blocked" && desired_version == delivered_version) {
        return Ok(());
    }
    let outcome = classify_observation(
        sheet_status,
        observed.as_deref(),
        &desired,
        last_delivered.as_deref(),
        desired_version > delivered_version,
    );
    match outcome {
        Observation::Unchanged => {}
        Observation::Manual => {
            let next_version = version + 1;
            sqlx::query("UPDATE badge_requests SET status = $2, observed_status = $2, observed_at = now(), version = $3, last_updated_by = 'sheets', row_updated_at = now(), updated_at = now() WHERE id = $1")
                .bind(request_id).bind(sheet_status).bind(next_version).execute(&mut *tx).await.map_err(|e| e.to_string())?;
            sqlx::query("UPDATE badge_outbox SET desired_status = $2, last_delivered_status = $2, desired_version = $3, delivered_version = $3, state = 'delivered', last_error = NULL, last_delivered_at = now(), updated_at = now() WHERE badge_request_id = $1")
                .bind(request_id).bind(sheet_status).bind(next_version).execute(&mut *tx).await.map_err(|e| e.to_string())?;
            sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, before_state, after_state) VALUES ($1,$2,'sheet_observed',$3,$4)")
                .bind(Uuid::new_v4()).bind(request_id)
                .bind(json!({"status":observed,"version":version}))
                .bind(json!({"status":sheet_status,"version":next_version,"editor":"unknown"}))
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
        Observation::Blocked => {
            if observed.as_deref() != Some(sheet_status) {
                let next_version = version + 1;
                sqlx::query("UPDATE badge_requests SET observed_status = $2, observed_at = now(), version = $3, updated_at = now() WHERE id = $1")
                    .bind(request_id).bind(sheet_status).bind(next_version).execute(&mut *tx).await.map_err(|e| e.to_string())?;
                sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, before_state, after_state) VALUES ($1,$2,'sheet_observed',$3,$4)")
                    .bind(Uuid::new_v4()).bind(request_id)
                    .bind(json!({"status":observed,"version":version}))
                    .bind(json!({"status":sheet_status,"version":next_version,"editor":"unknown","pending_intent":desired}))
                    .execute(&mut *tx).await.map_err(|e| e.to_string())?;
            }
            sqlx::query("UPDATE badge_outbox SET state = 'blocked', lease_until = NULL, last_error = 'Sheets Status changed while an action was pending', updated_at = now() WHERE badge_request_id = $1")
                .bind(request_id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn poll_google(pool: &PgPool, allowed_id: &str, credential: &str) -> Result<(), String> {
    let display_offset = crate::display_time::current(pool)
        .await
        .map_err(|e| e.to_string())?;
    let bindings = sqlx::query(
        "SELECT id, sheet_gid, column_mapping FROM badge_sheets WHERE spreadsheet_id = $1",
    )
    .bind(allowed_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    for binding in bindings {
        let sheet_id: Uuid = binding.get("id");
        let gid: i64 = binding.get("sheet_gid");
        let mapping: Mapping = serde_json::from_value(binding.get("column_mapping"))
            .map_err(|e| format!("BADGES mapping is invalid: {e}"))?;
        let (tab, rows) = sheets::read_tab(allowed_id, allowed_id, gid, credential).await?;
        let title = tab.title.replace('\'', "''");
        let headers = rows.first().ok_or("BADGES header row is missing")?;
        let columns = indexes(headers, &mapping).map_err(|e| format!("{e:?}"))?;
        let mut observed = HashMap::new();
        for (index, row) in rows.iter().enumerate().skip(1) {
            let raw_id = row_value(row, columns[&mapping.request_id]);
            let Ok(request_id) = Uuid::parse_str(raw_id) else {
                continue;
            };
            let status = row_value(row, columns[&mapping.status]);
            if !crate::badge_sheet_migration::TARGET_STATUSES.contains(&status) {
                return Err(format!("BADGES Request ID {request_id} has invalid Status"));
            }
            if observed
                .insert(request_id, (status.to_owned(), index + 1, row))
                .is_some()
            {
                return Err(format!("BADGES Request ID {request_id} is duplicated"));
            }
        }
        let mut metadata_cells = Vec::new();
        for (request_id, (status, row_no, sheet_row)) in observed {
            observe_one(pool, request_id, sheet_id, &status).await?;
            if let (Some(updated_header), Some(author_header)) =
                (&mapping.last_updated, &mapping.by_whom)
            {
                let current = sqlx::query("SELECT r.status, r.observed_status, o.state, o.desired_version, o.delivered_version, to_char(r.row_updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_label, r.last_updated_by FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.id = $1 AND r.badge_sheet_id = $2")
                    .bind(request_id).bind(sheet_id).fetch_optional(pool).await.map_err(|e| e.to_string())?;
                if let Some(current) = current {
                    let expected_status: String = current.get("status");
                    let confirmed = metadata_repair_allowed(
                        &status,
                        &expected_status,
                        current
                            .get::<Option<String>, _>("observed_status")
                            .as_deref(),
                        &current.get::<String, _>("state"),
                        current.get("desired_version"),
                        current.get("delivered_version"),
                    );
                    if confirmed {
                        let time = crate::display_time::format_iso(
                            &current.get::<String, _>("updated_label"),
                            display_offset,
                        )?;
                        let author: String = current.get("last_updated_by");
                        if row_value(sheet_row, columns[updated_header]) != time {
                            metadata_cells.push((
                                format!(
                                    "'{title}'!{}{row_no}",
                                    column_label(columns[updated_header])
                                ),
                                json!(time),
                            ));
                        }
                        if row_value(sheet_row, columns[author_header]) != author {
                            metadata_cells.push((
                                format!(
                                    "'{title}'!{}{row_no}",
                                    column_label(columns[author_header])
                                ),
                                json!(author),
                            ));
                        }
                    }
                }
            }
        }
        if !metadata_cells.is_empty() {
            sheets::write_cells(allowed_id, allowed_id, &metadata_cells, credential).await?;
        }
    }
    Ok(())
}

async fn claim(pool: &PgPool, allowed_id: &str) -> Result<Option<Item>, String> {
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let candidate = sqlx::query("SELECT o.id, o.badge_request_id, o.attempts, o.desired_version, o.last_delivered_status, s.spreadsheet_id, s.sheet_gid, s.column_mapping, c.name AS category, r.number, r.name, r.surname, r.univ, r.team, r.source, o.desired_status AS status, r.created_by_name, r.contest_name_snapshot, to_char(r.row_updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_label, r.last_updated_by FROM badge_outbox o JOIN badge_requests r ON r.id = o.badge_request_id JOIN badge_sheets s ON s.id = r.badge_sheet_id JOIN badge_categories c ON c.id = r.category_id WHERE s.spreadsheet_id = $1 AND ((o.state = 'pending' AND o.next_attempt_at <= now()) OR (o.state = 'inflight' AND o.lease_until < now())) ORDER BY o.created_at, o.id FOR UPDATE OF o SKIP LOCKED LIMIT 1")
        .bind(allowed_id).fetch_optional(&mut *tx).await.map_err(|e| e.to_string())?;
    let Some(row) = candidate else {
        return Ok(None);
    };
    let outbox_id: Uuid = row.get("id");
    sqlx::query("UPDATE badge_outbox SET state = 'inflight', lease_until = now() + interval '60 seconds', updated_at = now() WHERE id = $1")
        .bind(outbox_id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
    let mapping: Mapping = serde_json::from_value(row.get("column_mapping"))
        .map_err(|e| format!("BADGES mapping is invalid: {e}"))?;
    let metadata = mapping
        .last_updated
        .as_ref()
        .zip(mapping.by_whom.as_ref())
        .map(|_| (row.get("updated_label"), row.get("last_updated_by")));
    let request_id: Uuid = row.get("badge_request_id");
    let item = Item {
        outbox_id,
        attempts: row.get("attempts"),
        desired_version: row.get("desired_version"),
        last_delivered_status: row.get("last_delivered_status"),
        status: row.get("status"),
        spreadsheet_id: row.get("spreadsheet_id"),
        gid: row.get("sheet_gid"),
        mapping,
        printable: Printable {
            id: request_id,
            category: row.get("category"),
            number: row.get::<Option<String>, _>("number").unwrap_or_default(),
            name: row.get::<Option<String>, _>("name").unwrap_or_default(),
            surname: row.get::<Option<String>, _>("surname").unwrap_or_default(),
            univ: row.get::<Option<String>, _>("univ").unwrap_or_default(),
            team: row.get::<Option<String>, _>("team").unwrap_or_default(),
            source: row.get("source"),
            created_by: row
                .get::<Option<String>, _>("created_by_name")
                .unwrap_or_default(),
            contest: row
                .get::<Option<String>, _>("contest_name_snapshot")
                .unwrap_or_default(),
            metadata,
        },
    };
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(Some(item))
}

async fn deliver_google(item: &Item, allowed_id: &str, credential: &str) -> Result<(), Failure> {
    if item.spreadsheet_id != allowed_id {
        return Err(Failure::Blocked(
            "BADGES destination is not the authorized TEST sheet".into(),
        ));
    }
    let (tab, rows) = sheets::read_tab(&item.spreadsheet_id, allowed_id, item.gid, credential)
        .await
        .map_err(Failure::Retry)?;
    match prepare(
        &rows,
        &item.mapping,
        &item.printable,
        &item.status,
        item.last_delivered_status.as_deref(),
    )? {
        Delivery::Existing => return Ok(()),
        Delivery::UpdateStatus { row, column } => {
            let title = tab.title.replace('\'', "''");
            let mut cells = vec![(
                format!("'{title}'!{}{row}", column_label(column)),
                json!(item.status),
            )];
            if let (Some((updated, author)), Some(updated_header), Some(author_header)) = (
                &item.printable.metadata,
                &item.mapping.last_updated,
                &item.mapping.by_whom,
            ) {
                let indexes = indexes(&rows[0], &item.mapping)?;
                cells.push((
                    format!("'{title}'!{}{row}", column_label(indexes[updated_header])),
                    json!(updated),
                ));
                cells.push((
                    format!("'{title}'!{}{row}", column_label(indexes[author_header])),
                    json!(author),
                ));
            }
            sheets::write_cells(&item.spreadsheet_id, allowed_id, &cells, credential)
                .await
                .map_err(Failure::Retry)?;
        }
        Delivery::Append(values) => {
            let (client, token) =
                sheets::google_token(credential, "https://www.googleapis.com/auth/spreadsheets")
                    .await
                    .map_err(Failure::Retry)?;
            let title = tab.title.replace('\'', "''");
            let range = format!("'{title}'!A:ZZ");
            let url = reqwest::Url::parse(&format!(
                "https://sheets.googleapis.com/v4/spreadsheets/{}/values/{range}:append",
                item.spreadsheet_id
            ))
            .map_err(|_| Failure::Blocked("BADGES tab title cannot form a valid URL".into()))?;
            let request = client
                .post(url)
                .bearer_auth(&token)
                .query(&[
                    ("valueInputOption", "RAW"),
                    ("insertDataOption", "OVERWRITE"),
                ])
                .json(&json!({"values":[values]}));
            let response = crate::sheets_pacing::send(
                request,
                &item.spreadsheet_id,
                crate::sheets_pacing::Kind::Write,
                "BADGES append",
            )
            .await
            .map_err(Failure::Retry)?;
            if !response.status().is_success() {
                return Err(Failure::Retry(format!(
                    "BADGES append returned {}",
                    response.status()
                )));
            }
        }
    }
    let (_, after) = sheets::read_tab(&item.spreadsheet_id, allowed_id, item.gid, credential)
        .await
        .map_err(Failure::Retry)?;
    match prepare_with_write(
        &after,
        &item.mapping,
        &item.printable,
        &item.status,
        item.last_delivered_status.as_deref(),
        true,
    )? {
        Delivery::Existing => Ok(()),
        Delivery::Append(_) | Delivery::UpdateStatus { .. } => Err(Failure::Retry(
            "BADGES status delivery could not be verified".into(),
        )),
    }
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

pub async fn process_one_google(
    pool: &PgPool,
    allowed_id: &str,
    credential: &str,
) -> Result<bool, String> {
    let Some(mut item) = claim(pool, allowed_id).await? else {
        return Ok(false);
    };
    if let Some((utc, author)) = item.printable.metadata.take() {
        let offset = crate::display_time::current(pool)
            .await
            .map_err(|e| e.to_string())?;
        let shown = crate::display_time::format_iso(&utc, offset)?;
        item.printable.metadata = Some((shown, author));
    }
    match deliver_google(&item, allowed_id, credential).await {
        Ok(()) => {
            let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
            let changed = sqlx::query("UPDATE badge_outbox SET delivered_version = GREATEST(delivered_version, $2), last_delivered_status = $3, state = CASE WHEN desired_version = $2 THEN 'delivered' ELSE 'pending' END, lease_until = NULL, last_error = NULL, last_delivered_at = now(), updated_at = now() WHERE id = $1 AND desired_version >= $2 AND delivered_version < $2")
                .bind(item.outbox_id).bind(item.desired_version).bind(&item.status).execute(&mut *tx).await.map_err(|e| e.to_string())?;
            if changed.rows_affected() > 0 {
                sqlx::query("UPDATE badge_requests SET observed_status = $2, observed_at = now() WHERE id = $1")
                    .bind(item.printable.id).bind(&item.status).execute(&mut *tx).await.map_err(|e| e.to_string())?;
                crate::replacement_badges::finish_queued_cancellation(
                    &mut tx,
                    item.printable.id,
                    &item.status,
                )
                .await?;
            }
            tx.commit().await.map_err(|e| e.to_string())?;
        }
        Err(Failure::Blocked(reason)) => {
            sqlx::query("UPDATE badge_outbox SET state = 'blocked', lease_until = NULL, last_error = $2, updated_at = now() WHERE id = $1 AND state = 'inflight' AND desired_version = $3")
                .bind(item.outbox_id).bind(reason).bind(item.desired_version).execute(pool).await.map_err(|e| e.to_string())?;
        }
        Err(Failure::Retry(reason)) => {
            let delay = 2_i32
                .saturating_pow((item.attempts + 1).min(9) as u32)
                .min(600);
            sqlx::query("UPDATE badge_outbox SET state = 'pending', lease_until = NULL, attempts = attempts + 1, next_attempt_at = now() + ($2 * interval '1 second'), last_error = $3, updated_at = now() WHERE id = $1 AND state = 'inflight' AND desired_version = $4")
                .bind(item.outbox_id).bind(delay).bind(reason).bind(item.desired_version).execute(pool).await.map_err(|e| e.to_string())?;
        }
    }
    Ok(true)
}

fn badge_poll_interval(raw: Option<&str>) -> Duration {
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

pub async fn run_worker(pool: PgPool, allowed_id: String, credential: String) {
    let base_poll_interval =
        badge_poll_interval(std::env::var("SHEETS_BADGES_POLL_SECONDS").ok().as_deref());
    let mut poll_interval = base_poll_interval;
    let mut last_poll = Instant::now() - base_poll_interval;
    let mut last_catalog_sync = Instant::now() - Duration::from_secs(30);
    loop {
        if last_catalog_sync.elapsed() >= Duration::from_secs(30) {
            if crate::badge_catalog::sync_one(&pool, &allowed_id, &credential)
                .await
                .is_err()
            {
                crate::ops_logging::event("error", "badge_catalog", "rules_sync_failed");
            }
            last_catalog_sync = Instant::now();
        }
        if last_poll.elapsed() >= poll_interval {
            let failed = match poll_google(&pool, &allowed_id, &credential).await {
                Ok(()) => false,
                Err(_) => {
                    crate::ops_logging::event("error", "badge_outbox", "poll_failed");
                    true
                }
            };
            poll_interval = next_poll_interval(poll_interval, base_poll_interval, failed);
            last_poll = Instant::now();
        }
        if process_one_google(&pool, &allowed_id, &credential)
            .await
            .is_err()
        {
            crate::ops_logging::event("error", "badge_outbox", "delivery_failed");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "writes one deterministic fictional request to the authorized TEST BADGES queue"]
    async fn live_append_preserves_existing_rows_and_recovers_by_request_id() {
        let id = std::env::var("BADGES_TEST_SPREADSHEET_ID").expect("authorized test sheet ID");
        let credential = std::env::var("GOOGLE_SERVICE_ACCOUNT_FILE").expect("service account");
        let tabs = sheets::list_tabs(&id, &id, &credential).await.unwrap();
        let gid = tabs
            .iter()
            .find(|tab| tab.title == "queue")
            .expect("queue")
            .gid;
        let (_, before) = sheets::read_tab(&id, &id, gid, &credential).await.unwrap();
        let request_id = Uuid::parse_str("f85f05a4-3cf8-4c93-9399-d73cc7797a36").unwrap();
        let already_present = before
            .iter()
            .any(|row| row.first() == Some(&request_id.to_string()));
        let mut mapping = mapping();
        mapping.last_updated = Some("Last updated".into());
        mapping.by_whom = Some("By whom".into());
        let item = Item {
            outbox_id: Uuid::new_v4(),
            attempts: 0,
            desired_version: 1,
            last_delivered_status: None,
            status: "Pending".into(),
            spreadsheet_id: id.clone(),
            gid,
            mapping,
            printable: Printable {
                id: request_id,
                category: "Staff".into(),
                number: "".into(),
                name: "Fixture".into(),
                surname: "Volunteer".into(),
                univ: "Test event".into(),
                team: "Test desk".into(),
                source: "manual".into(),
                created_by: "test-fixture".into(),
                contest: "".into(),
                metadata: Some(("2026-11-29T00:00:00.000Z".into(), "test-fixture".into())),
            },
        };
        deliver_google(&item, &id, &credential).await.unwrap();
        deliver_google(&item, &id, &credential).await.unwrap();
        let (_, after) = sheets::read_tab(&id, &id, gid, &credential).await.unwrap();
        for (old, current) in before.iter().zip(after.iter()) {
            assert_eq!(old, current, "append changed an existing TEST BADGES row");
        }
        assert_eq!(after.len(), before.len() + usize::from(!already_present));
        assert_eq!(
            after
                .iter()
                .filter(|row| row.first() == Some(&request_id.to_string()))
                .count(),
            1
        );
    }

    fn mapping() -> Mapping {
        serde_json::from_value(crate::badge_sheet_migration::default_mapping()).unwrap()
    }

    #[test]
    fn request_id_prevents_repeat_append_and_preserves_number_text() {
        let item = Printable {
            id: Uuid::new_v4(),
            category: "Contestant".into(),
            number: "007".into(),
            name: "Avery".into(),
            surname: String::new(),
            univ: String::new(),
            team: String::new(),
            source: "manual".into(),
            created_by: "Alex".into(),
            contest: String::new(),
            metadata: None,
        };
        let headers = [
            "Request ID",
            "Category",
            "Number",
            "Name",
            "Surname",
            "Univ",
            "Team",
            "Legacy Printed",
            "Legacy Cancelled",
            "Legacy Revision",
            "Source",
            "Created by",
            "Contest",
            "Status",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        let mut rows = vec![headers];
        let Delivery::Append(row) = prepare(&rows, &mapping(), &item, "Pending", None).unwrap()
        else {
            panic!("must append")
        };
        assert_eq!(row[2], "007");
        assert_eq!(row[13], "Pending");
        rows.push(row);
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Pending", None).unwrap(),
            Delivery::Existing
        ));
        assert!(matches!(
            prepare(
                &[rows[0].clone(), rows[1].clone(), rows[1].clone()],
                &mapping(),
                &item,
                "Pending",
                None
            ),
            Err(Failure::Blocked(_))
        ));
        rows[1][3] = "Changed".into();
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Pending", None),
            Err(Failure::Blocked(_))
        ));
        let another = Printable {
            id: Uuid::new_v4(),
            ..item
        };
        assert!(matches!(
            prepare(&[rows[0].clone(), Vec::new(), rows[1].clone()],
                &mapping(), &another, "Pending", None),
            Err(Failure::Blocked(message)) if message.contains("boundary is ambiguous")
        ));
    }

    #[test]
    fn status_delivery_only_updates_known_state_including_printed_transitions() {
        let item = Printable {
            id: Uuid::new_v4(),
            category: "Contestant".into(),
            number: "007".into(),
            name: "Avery".into(),
            surname: "Carter".into(),
            univ: "Northbridge".into(),
            team: "Lights".into(),
            source: "replacement".into(),
            created_by: "Alex".into(),
            contest: "Round A".into(),
            metadata: None,
        };
        let headers = [
            "Request ID",
            "Category",
            "Number",
            "Name",
            "Surname",
            "Univ",
            "Team",
            "Legacy Printed",
            "Legacy Cancelled",
            "Legacy Revision",
            "Source",
            "Created by",
            "Contest",
            "Status",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        let mut rows = vec![headers];
        let Delivery::Append(row) = prepare(&rows, &mapping(), &item, "Cancelled", None).unwrap()
        else {
            panic!("append cancelled request")
        };
        assert_eq!(row[13], "Cancelled");
        rows.push(row);
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", None),
            Ok(Delivery::Existing)
        ));
        rows[1][13] = "Pending".into();
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", None),
            Ok(Delivery::UpdateStatus { row: 2, column: 13 })
        ));
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", Some("Pending")),
            Ok(Delivery::UpdateStatus { row: 2, column: 13 })
        ));
        rows[1][13] = "Accepted".into();
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", Some("Pending")),
            Err(Failure::Blocked(_))
        ));
        rows[1][13] = "Printed".into();
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", Some("Pending")),
            Err(Failure::Blocked(_))
        ));
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", Some("Printed")),
            Ok(Delivery::UpdateStatus { row: 2, column: 13 })
        ));
        rows[1][13] = "Cancelled".into();
        assert!(matches!(
            prepare(&rows, &mapping(), &item, "Cancelled", Some("Pending")),
            Err(Failure::Blocked(message)) if message.contains("delivery is uncertain")
        ));
        assert!(matches!(
            prepare_with_write(&rows, &mapping(), &item, "Cancelled", Some("Pending"), true),
            Ok(Delivery::Existing)
        ));
    }

    #[test]
    fn sheet_observation_keeps_pending_intent_separate() {
        assert_eq!(
            classify_observation(
                "Printed",
                Some("Accepted"),
                "Accepted",
                Some("Accepted"),
                false
            ),
            Observation::Manual
        );
        assert_eq!(
            classify_observation(
                "Accepted",
                Some("Pending"),
                "Accepted",
                Some("Pending"),
                true
            ),
            Observation::Blocked
        );
        assert_eq!(
            classify_observation(
                "Rejected",
                Some("Pending"),
                "Accepted",
                Some("Pending"),
                true
            ),
            Observation::Blocked
        );
        assert_eq!(
            classify_observation(
                "Pending",
                Some("Pending"),
                "Accepted",
                Some("Pending"),
                true
            ),
            Observation::Unchanged
        );
        assert_eq!(
            classify_observation(
                "Pending",
                Some("Rejected"),
                "Accepted",
                Some("Pending"),
                true
            ),
            Observation::Blocked
        );
        assert_eq!(
            classify_observation("Pending", None, "Pending", None, true),
            Observation::Unchanged
        );
        assert!(!metadata_repair_allowed(
            "Accepted",
            "Accepted",
            Some("Accepted"),
            "blocked",
            3,
            2
        ));
        assert!(!metadata_repair_allowed(
            "Accepted",
            "Accepted",
            Some("Accepted"),
            "pending",
            3,
            2
        ));
        assert!(metadata_repair_allowed(
            "Accepted",
            "Accepted",
            Some("Accepted"),
            "delivered",
            3,
            3
        ));
    }

    #[test]
    fn badges_poll_interval_defaults_and_backs_off_with_a_cap() {
        assert_eq!(badge_poll_interval(None), Duration::from_secs(60));
        assert_eq!(
            badge_poll_interval(Some("invalid")),
            Duration::from_secs(60)
        );
        assert_eq!(badge_poll_interval(Some("1")), Duration::from_secs(15));
        assert_eq!(badge_poll_interval(Some("900")), Duration::from_secs(600));

        let base = badge_poll_interval(Some("60"));
        let delayed = next_poll_interval(base, base, true);
        assert_eq!(delayed, Duration::from_secs(120));
        assert_eq!(next_poll_interval(delayed, base, false), base);
        assert_eq!(
            next_poll_interval(Duration::from_secs(512), base, true),
            Duration::from_secs(600)
        );
    }

    #[tokio::test]
    #[ignore = "requires TEST_DATABASE_URL pointing to a disposable PostgreSQL database"]
    async fn sheet_observation_records_reverse_transition_and_blocks_racing_intent() {
        let url = std::env::var("TEST_DATABASE_URL").unwrap();
        let pool = PgPool::connect(&url).await.unwrap();
        let database: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(database.ends_with("_test"));
        crate::migrate(&pool).await.unwrap();
        let sheet = Uuid::new_v4();
        let category = Uuid::new_v4();
        let request = Uuid::new_v4();
        sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping) VALUES ($1,$2,0,'https://docs.google.com/spreadsheets/d/TEST/edit?gid=0',$3)")
            .bind(sheet).bind(format!("TEST_{}", sheet.simple()))
            .bind(crate::badge_sheet_migration::default_mapping())
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex) VALUES ($1,$2,'Guest','#FFB916')")
            .bind(category).bind(sheet).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO badge_requests (id, badge_sheet_id, source, category_id, name, status, observed_status, version) VALUES ($1,$2,'manual',$3,'Avery','Printed','Printed',1)")
            .bind(request).bind(sheet).bind(category).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO badge_outbox (id, badge_request_id, state, desired_status, desired_version, delivered_version, last_delivered_status) VALUES ($1,$2,'delivered','Printed',1,1,'Printed')")
            .bind(Uuid::new_v4()).bind(request).execute(&pool).await.unwrap();

        observe_one(&pool, request, sheet, "Pending").await.unwrap();
        let reversed = sqlx::query(
            "SELECT status, observed_status, version FROM badge_requests WHERE id = $1",
        )
        .bind(request)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(reversed.get::<String, _>("status"), "Pending");
        assert_eq!(
            reversed
                .get::<Option<String>, _>("observed_status")
                .as_deref(),
            Some("Pending")
        );
        assert_eq!(reversed.get::<i64, _>("version"), 2);

        sqlx::query("UPDATE badge_requests SET status = 'Accepted', version = 3 WHERE id = $1")
            .bind(request)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE badge_outbox SET desired_status = 'Accepted', desired_version = 3, state = 'pending' WHERE badge_request_id = $1")
            .bind(request).execute(&pool).await.unwrap();
        observe_one(&pool, request, sheet, "Pending").await.unwrap();
        let still_pending: String =
            sqlx::query_scalar("SELECT state FROM badge_outbox WHERE badge_request_id = $1")
                .bind(request)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(still_pending, "pending");
        observe_one(&pool, request, sheet, "Rejected")
            .await
            .unwrap();
        observe_one(&pool, request, sheet, "Rejected")
            .await
            .unwrap();
        observe_one(&pool, request, sheet, "Accepted")
            .await
            .unwrap();
        let blocked = sqlx::query("SELECT r.status, r.observed_status, r.version, o.state, o.desired_status, o.last_delivered_status FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.id = $1")
            .bind(request).fetch_one(&pool).await.unwrap();
        assert_eq!(blocked.get::<String, _>("status"), "Accepted");
        assert_eq!(
            blocked
                .get::<Option<String>, _>("observed_status")
                .as_deref(),
            Some("Accepted")
        );
        assert_eq!(blocked.get::<i64, _>("version"), 5);
        assert_eq!(blocked.get::<String, _>("state"), "blocked");
        assert_eq!(blocked.get::<String, _>("desired_status"), "Accepted");
        assert_eq!(
            blocked
                .get::<Option<String>, _>("last_delivered_status")
                .as_deref(),
            Some("Pending")
        );
        let events: i64 = sqlx::query_scalar("SELECT count(*) FROM badge_request_audit WHERE badge_request_id = $1 AND action = 'sheet_observed'")
            .bind(request).fetch_one(&pool).await.unwrap();
        assert_eq!(events, 3);
    }
}
