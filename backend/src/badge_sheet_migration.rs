//! Explicit, restartable migration of the authorized historical TEST BADGES tab.
//! Legacy values stay in hidden columns for audit; new writes use Status only.
use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::sheets::{self, HeaderAppend};
use crate::sheets_pacing::{self, Kind};

pub const TARGET_STATUSES: [&str; 9] = [
    "Pending",
    "Accepted",
    "Printed",
    "Sent to desk",
    "Awaiting pickup",
    "At desk",
    "Handed out",
    "Rejected",
    "Cancelled",
];
pub const DEFAULT_CATEGORIES: [(&str, &str); 7] = [
    ("Contestant", "#B72D20"),
    ("Contestant school", "#F4AAF5"),
    ("Judge", "#5085C5"),
    ("Judge school", "#810087"),
    ("Staff", "#3DBB6B"),
    ("Coach", "#FFB916"),
    ("Guest", "#FFB916"),
];
const STATUS_COLORS: [(&str, &str); 9] = [
    ("Pending", "#FFF2CC"),
    ("Accepted", "#D9EAD3"),
    ("Printed", "#C9DAF8"),
    ("Sent to desk", "#E8DEF8"),
    ("Awaiting pickup", "#FFE0B2"),
    ("At desk", "#D0F0EC"),
    ("Handed out", "#C7EED8"),
    ("Rejected", "#F4CCCC"),
    ("Cancelled", "#E7E6E6"),
];

fn queue_rule_requests(
    gid: i64,
    category_column: usize,
    status_column: usize,
    categories: &[(String, String)],
    existing: &[Value],
) -> Vec<Value> {
    let mut requests = Vec::new();
    for (column, values) in [
        (
            category_column,
            categories
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
        ),
        (status_column, TARGET_STATUSES.to_vec()),
    ] {
        let range = json!({"sheetId":gid,"startRowIndex":1,
            "startColumnIndex":column,"endColumnIndex":column+1});
        requests.push(json!({"setDataValidation":{"range":range,"rule":{
            "condition":{"type":"ONE_OF_LIST","values":values.iter().map(|value|
                json!({"userEnteredValue":value})).collect::<Vec<_>>()},
            "strict":true,"showCustomUi":true}}}));
    }
    let mut stale: Vec<_> = existing
        .iter()
        .enumerate()
        .filter_map(|(index, rule)| {
            let ranges = rule.get("ranges")?.as_array()?;
            if ranges.len() != 1
                || rule.pointer("/booleanRule/condition/type")?.as_str()? != "TEXT_EQ"
            {
                return None;
            }
            let range = &ranges[0];
            let column = range.get("startColumnIndex")?.as_u64()? as usize;
            let value = rule
                .pointer("/booleanRule/condition/values/0/userEnteredValue")?
                .as_str()?;
            let managed = if column == status_column {
                TARGET_STATUSES.contains(&value)
            } else {
                categories.iter().any(|(name, _)| name == value)
                    || DEFAULT_CATEGORIES.iter().any(|(name, _)| *name == value)
            };
            (range.get("sheetId").and_then(Value::as_i64).unwrap_or(0) == gid
                && (column == category_column || column == status_column)
                && managed
                && range.get("endColumnIndex")?.as_u64()? == (column + 1) as u64
                && range.get("startRowIndex")?.as_u64()? >= 1)
                .then_some(index)
        })
        .collect();
    stale.sort_unstable_by(|a, b| b.cmp(a));
    for index in stale {
        requests.push(json!({"deleteConditionalFormatRule":{"sheetId":gid,"index":index}}));
    }
    for (column, value, hex) in categories
        .iter()
        .map(|(name, hex)| (category_column, name.as_str(), hex.as_str()))
        .chain(
            STATUS_COLORS
                .iter()
                .map(|(status, hex)| (status_column, *status, *hex)),
        )
    {
        let range = json!({"sheetId":gid,"startRowIndex":1,
            "startColumnIndex":column,"endColumnIndex":column+1});
        requests.push(json!({"addConditionalFormatRule":{"rule":{"ranges":[range],
            "booleanRule":{"condition":{"type":"TEXT_EQ","values":[{"userEnteredValue":value}]},
            "format":{"backgroundColor":color(hex)}}},"index":0}}));
    }
    requests
}

pub async fn ensure_queue_rules(
    id: &str,
    allowed_id: &str,
    gid: i64,
    category_header: &str,
    status_header: &str,
    categories: &[(String, String)],
    credential: &str,
) -> Result<(), String> {
    if id != allowed_id || categories.is_empty() {
        return Err("Only an authorized BADGES test sheet with a catalog may be formatted".into());
    }
    let (_, rows) = sheets::read_tab(id, allowed_id, gid, credential).await?;
    let headers = rows.first().ok_or("BADGES header row is missing")?;
    let category_column = column(headers, &[category_header])?;
    let status_column = column(headers, &[status_header])?;
    if category_column == status_column {
        return Err("BADGES Category and Status must use different columns".into());
    }
    let (client, token) =
        sheets::google_token(credential, "https://www.googleapis.com/auth/spreadsheets").await?;
    let request = client
        .get(format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{id}"
        ))
        .bearer_auth(&token)
        .query(&[("fields", "sheets(properties(sheetId),conditionalFormats)")]);
    let metadata: Value = sheets_pacing::send(request, id, Kind::Read, "BADGES rule metadata")
        .await?
        .error_for_status()
        .map_err(|e| format!("BADGES rule metadata returned {e}"))?
        .json()
        .await
        .map_err(|_| "Invalid BADGES rule metadata")?;
    let sheet = metadata
        .get("sheets")
        .and_then(Value::as_array)
        .and_then(|sheets| {
            sheets.iter().find(|sheet| {
                sheet.pointer("/properties/sheetId").and_then(Value::as_i64) == Some(gid)
            })
        })
        .ok_or("BADGES target tab disappeared")?;
    let existing = sheet
        .get("conditionalFormats")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let requests = queue_rule_requests(gid, category_column, status_column, categories, existing);
    let request = client
        .post(format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{id}:batchUpdate"
        ))
        .bearer_auth(&token)
        .json(&json!({"requests":requests}));
    sheets_pacing::send(request, id, Kind::Write, "BADGES rules update")
        .await?
        .error_for_status()
        .map_err(|e| format!("BADGES rules update returned {e}"))?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct MigrationPlan {
    pub digest: String,
    pub row_count: usize,
    pub already_migrated: bool,
    pub status_column: usize,
    pub status_cells: Vec<(usize, String)>,
    pub printed_column: usize,
    pub cancelled_column: usize,
    pub revision_column: usize,
}

fn column(headers: &[String], names: &[&str]) -> Result<usize, String> {
    let matches: Vec<_> = headers
        .iter()
        .enumerate()
        .filter(|(_, header)| names.contains(&header.as_str()))
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => Err(format!("Missing BADGES column: {}", names[0])),
        _ => Err(format!("Duplicate BADGES column: {}", names[0])),
    }
}

pub fn plan(rows: &[Vec<String>]) -> Result<MigrationPlan, String> {
    let headers = rows.first().ok_or("BADGES has no header row")?;
    let request_id = column(headers, &["Request ID"])?;
    let printed = column(headers, &["Printed", "Legacy Printed"])?;
    let cancelled = column(headers, &["Cancelled", "Legacy Cancelled"])?;
    let revision = column(headers, &["Revision", "Legacy Revision"])?;
    for name in [
        "Category",
        "Number",
        "Name",
        "Surname",
        "Univ",
        "Team",
        "Source",
        "Created by",
        "Contest",
    ] {
        column(headers, &[name])?;
    }
    let status_positions: Vec<_> = headers
        .iter()
        .enumerate()
        .filter(|(_, h)| h == &"Status")
        .map(|(i, _)| i)
        .collect();
    let status = match status_positions.as_slice() {
        [] => headers.len(),
        [index] => *index,
        _ => return Err("Duplicate BADGES Status column".into()),
    };
    let mut seen = HashSet::new();
    let mut cells = Vec::new();
    let mut count = 0;
    for (offset, row) in rows.iter().enumerate().skip(1) {
        if row.iter().all(|value| value.trim().is_empty()) {
            continue;
        }
        count += 1;
        let key = row.get(request_id).map(|v| v.trim()).unwrap_or("");
        if Uuid::parse_str(key).is_err() || !seen.insert(key.to_owned()) {
            return Err(format!(
                "BADGES row {} has a missing, invalid, or duplicate Request ID",
                offset + 1
            ));
        }
        let old_printed = row.get(printed).map(|v| v.as_str()).unwrap_or("");
        let old_cancelled = row.get(cancelled).map(|v| v.as_str()).unwrap_or("");
        if !["", "TRUE", "FALSE"].contains(&old_printed)
            || !["", "TRUE", "FALSE"].contains(&old_cancelled)
        {
            return Err(format!(
                "BADGES row {} has a non-boolean legacy value",
                offset + 1
            ));
        }
        if old_printed == "TRUE" && old_cancelled == "TRUE" {
            return Err(format!(
                "BADGES row {} has both Printed and Cancelled set",
                offset + 1
            ));
        }
        let existing = row.get(status).map(|v| v.trim()).unwrap_or("");
        if !existing.is_empty() && !TARGET_STATUSES.contains(&existing) {
            return Err(format!(
                "BADGES row {} has an unsupported Status",
                offset + 1
            ));
        }
        if existing.is_empty() {
            let derived = if old_cancelled == "TRUE" {
                "Cancelled"
            } else if old_printed == "TRUE" {
                "Printed"
            } else {
                "Pending"
            };
            cells.push((offset + 1, derived.to_owned()));
        }
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(rows).map_err(|e| e.to_string())?)
    );
    Ok(MigrationPlan {
        digest,
        row_count: count,
        already_migrated: status_positions.len() == 1
            && cells.is_empty()
            && headers[printed] == "Legacy Printed",
        status_column: status,
        status_cells: cells,
        printed_column: printed,
        cancelled_column: cancelled,
        revision_column: revision,
    })
}

fn column_a1(mut index: usize) -> String {
    let mut result = String::new();
    loop {
        result.insert(0, (b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    result
}

fn color(hex: &str) -> Value {
    json!({"red":u8::from_str_radix(&hex[1..3],16).unwrap() as f64 / 255.0,
        "green":u8::from_str_radix(&hex[3..5],16).unwrap() as f64 / 255.0,
        "blue":u8::from_str_radix(&hex[5..7],16).unwrap() as f64 / 255.0})
}

fn same_rgb(actual: Option<&Value>, expected: &Value) -> bool {
    ["red", "green", "blue"].iter().all(|channel| {
        let left = actual
            .and_then(|v| v.get(channel))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let right = expected.get(channel).and_then(Value::as_f64).unwrap_or(0.0);
        (left - right).abs() < 0.00001
    })
}

fn same_status_range(actual: &Value, gid: i64, column: usize) -> bool {
    actual.get("sheetId").and_then(Value::as_i64) == Some(gid)
        && actual.get("startRowIndex").and_then(Value::as_u64) == Some(1)
        && actual.get("startColumnIndex").and_then(Value::as_u64) == Some(column as u64)
        && actual.get("endColumnIndex").and_then(Value::as_u64) == Some(column as u64 + 1)
        && actual.get("endRowIndex").is_none()
}

fn status_format_requests(
    gid: i64,
    status_column: usize,
    existing: &[Value],
) -> Result<Vec<Value>, String> {
    let range = json!({"sheetId":gid,"startRowIndex":1,"startColumnIndex":status_column,"endColumnIndex":status_column+1});
    let mut requests = vec![
        json!({"setDataValidation":{"range":range,"rule":{"condition":{"type":"ONE_OF_LIST",
        "values":TARGET_STATUSES.iter().map(|s|json!({"userEnteredValue":s})).collect::<Vec<_>>()},"strict":true,"showCustomUi":true}}}),
    ];
    for (status, hex) in STATUS_COLORS {
        let matches: Vec<_> = existing
            .iter()
            .filter(|rule| {
                rule.get("ranges")
                    .and_then(Value::as_array)
                    .is_some_and(|ranges| {
                        ranges.len() == 1 && same_status_range(&ranges[0], gid, status_column)
                    })
                    && rule
                        .pointer("/booleanRule/condition/type")
                        .and_then(Value::as_str)
                        == Some("TEXT_EQ")
                    && rule
                        .pointer("/booleanRule/condition/values/0/userEnteredValue")
                        .and_then(Value::as_str)
                        == Some(status)
            })
            .collect();
        if matches.len() > 1 {
            return Err(format!("Duplicate {status} color rules in BADGES"));
        }
        if let Some(rule) = matches.first() {
            let current = rule
                .pointer("/booleanRule/format/backgroundColor")
                .or_else(|| rule.pointer("/booleanRule/format/backgroundColorStyle/rgbColor"));
            if !same_rgb(current, &color(hex)) {
                return Err(format!(
                    "Existing {status} color rule differs from the target palette"
                ));
            }
        } else {
            requests.push(
                json!({"addConditionalFormatRule":{"rule":{"ranges":[range],"booleanRule":{
                "condition":{"type":"TEXT_EQ","values":[{"userEnteredValue":status}]},
                "format":{"backgroundColor":color(hex)}}},"index":0}}),
            );
        }
    }
    Ok(requests)
}

pub async fn migrate_live(
    id: &str,
    allowed_id: &str,
    gid: i64,
    credential: &str,
    expected_digest: Option<&str>,
) -> Result<MigrationPlan, String> {
    if id != allowed_id {
        return Err("Only the authorized TEST BADGES spreadsheet may be migrated".into());
    }
    let (info, rows) = sheets::read_tab(id, allowed_id, gid, credential).await?;
    let planned = plan(&rows)?;
    let Some(expected_digest) = expected_digest else {
        return Ok(planned);
    };
    if expected_digest != planned.digest {
        return Err("BADGES changed after dry run; review a new plan".into());
    }
    let (client, token) =
        sheets::google_token(credential, "https://www.googleapis.com/auth/spreadsheets").await?;
    let request = client
        .get(format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{id}"
        ))
        .bearer_auth(&token)
        .query(&[("fields", "sheets(properties(sheetId),conditionalFormats)")]);
    let metadata: Value = sheets_pacing::send(request, id, Kind::Read, "BADGES metadata request")
        .await?
        .error_for_status()
        .map_err(|e| format!("BADGES metadata returned {e}"))?
        .json()
        .await
        .map_err(|_| "Invalid BADGES metadata")?;
    let rules = metadata
        .get("sheets")
        .and_then(Value::as_array)
        .and_then(|sheets| {
            sheets.iter().find(|sheet| {
                sheet.pointer("/properties/sheetId").and_then(Value::as_i64) == Some(gid)
            })
        })
        .and_then(|sheet| sheet.get("conditionalFormats"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut requests = status_format_requests(gid, planned.status_column, &rules)?;
    if planned.status_column == rows[0].len() {
        sheets::append_headers(
            id,
            allowed_id,
            &HeaderAppend {
                gid,
                column_count: info.column_count,
                start_column: planned.status_column,
                headers: &["Status".to_owned()],
                checkbox_headers: &[],
                occupied_row_indices: &[],
            },
            credential,
        )
        .await?;
    }
    if !planned.status_cells.is_empty() {
        let data: Vec<_> = planned.status_cells.iter().map(|(row, value)| json!({
            "range":format!("'{}'!{}{}",info.title.replace('\'', "''"),column_a1(planned.status_column),row),
            "values":[[value]]})).collect();
        let request = client
            .post(format!(
                "https://sheets.googleapis.com/v4/spreadsheets/{id}/values:batchUpdate"
            ))
            .bearer_auth(&token)
            .json(&json!({"valueInputOption":"RAW","data":data}));
        sheets_pacing::send(request, id, Kind::Write, "BADGES status write")
            .await?
            .error_for_status()
            .map_err(|e| format!("BADGES status write returned {e}"))?;
    }
    for (index, title) in [
        (planned.printed_column, "Legacy Printed"),
        (planned.cancelled_column, "Legacy Cancelled"),
        (planned.revision_column, "Legacy Revision"),
    ] {
        if rows[0][index] != title {
            requests.push(json!({"updateCells":{"start":{"sheetId":gid,"rowIndex":0,"columnIndex":index},
                "rows":[{"values":[{"userEnteredValue":{"stringValue":title}}]}],"fields":"userEnteredValue"}}));
        }
        requests.push(
            json!({"setDataValidation":{"range":{"sheetId":gid,"startRowIndex":1,
            "startColumnIndex":index,"endColumnIndex":index+1}}}),
        );
        requests.push(json!({"updateDimensionProperties":{"range":{"sheetId":gid,"dimension":"COLUMNS",
            "startIndex":index,"endIndex":index+1},"properties":{"hiddenByUser":true},"fields":"hiddenByUser"}}));
    }
    let request = client
        .post(format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{id}:batchUpdate"
        ))
        .bearer_auth(&token)
        .json(&json!({"requests":requests}));
    sheets_pacing::send(request, id, Kind::Write, "BADGES formatting")
        .await?
        .error_for_status()
        .map_err(|e| format!("BADGES formatting returned {e}"))?;
    let (_, after) = sheets::read_tab(id, allowed_id, gid, credential).await?;
    let verified = plan(&after)?;
    if !verified.already_migrated || verified.row_count != planned.row_count {
        return Err("BADGES migration could not be verified; inspect the test sheet".into());
    }
    Ok(verified)
}

pub fn target_mapping(old: &Value) -> Result<Value, String> {
    let object = old.as_object().ok_or("BADGES mapping must be an object")?;
    let mut mapped: HashMap<String, Value> = object
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for key in ["printed", "cancelled", "revision"] {
        mapped.remove(key);
    }
    mapped.insert("status".into(), Value::String("Status".into()));
    Ok(json!(mapped))
}

pub fn default_mapping() -> Value {
    json!({"request_id":"Request ID","category":"Category","number":"Number",
        "name":"Name","surname":"Surname","univ":"Univ","team":"Team",
        "status":"Status","source":"Source","created_by":"Created by","contest":"Contest"})
}

/// Finalize the TEST fixture in PostgreSQL after the physical sheet has been verified.
/// Repeating this operation never inserts the same historical Request ID twice.
pub async fn finalize_test_migration(
    pool: &PgPool,
    spreadsheet_id: &str,
    allowed_id: &str,
    gid: i64,
    credential: &str,
) -> Result<(Uuid, usize), String> {
    if spreadsheet_id != allowed_id {
        return Err("Only the authorized TEST BADGES spreadsheet may be imported".into());
    }
    let (_, rows) = sheets::read_tab(spreadsheet_id, allowed_id, gid, credential).await?;
    let planned = plan(&rows)?;
    if !planned.already_migrated {
        return Err("TEST BADGES Status migration has not been verified".into());
    }
    let headers = &rows[0];
    let names = [
        "Request ID",
        "Category",
        "Number",
        "Name",
        "Surname",
        "Univ",
        "Team",
        "Status",
        "Source",
        "Created by",
        "Contest",
    ];
    let indices: Vec<_> = names
        .iter()
        .map(|name| column(headers, &[*name]))
        .collect::<Result<_, _>>()?;
    let existing_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM badge_sheets WHERE spreadsheet_id <> $1")
            .bind(spreadsheet_id)
            .fetch_one(pool)
            .await
            .map_err(|e| e.to_string())?;
    if existing_count != 0 {
        return Err("This installation already has another BADGES system".into());
    }
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let stored = sqlx::query("SELECT id, sheet_gid, column_mapping FROM badge_sheets WHERE spreadsheet_id = $1 FOR UPDATE")
        .bind(spreadsheet_id).fetch_optional(&mut *tx).await.map_err(|e| e.to_string())?;
    let sheet_id = if let Some(row) = stored {
        if row.get::<i64, _>("sheet_gid") != gid {
            return Err("Stored BADGES gid differs from the test tab".into());
        }
        let id: Uuid = row.get("id");
        let old: Value = row.get("column_mapping");
        if old != default_mapping() {
            if target_mapping(&old)? != default_mapping() {
                return Err("Stored BADGES mapping is not the expected legacy mapping".into());
            }
            sqlx::query("UPDATE badge_sheets SET column_mapping = $2, mapping_version = mapping_version + 1, last_checked_at = now() WHERE id = $1")
                .bind(id).bind(default_mapping()).execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
        id
    } else {
        let id = Uuid::new_v4();
        let url = format!("https://docs.google.com/spreadsheets/d/{spreadsheet_id}/edit?gid={gid}");
        sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping, last_checked_at) VALUES ($1,$2,$3,$4,$5,now())")
            .bind(id).bind(spreadsheet_id).bind(gid).bind(url).bind(default_mapping())
            .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        id
    };
    for (sort_order, (name, hex)) in DEFAULT_CATEGORIES.iter().enumerate() {
        sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order) VALUES ($1,$2,$3,$4,$5) ON CONFLICT (badge_sheet_id, name) DO NOTHING")
            .bind(Uuid::new_v4()).bind(sheet_id).bind(name).bind(hex).bind(sort_order as i32)
            .execute(&mut *tx).await.map_err(|e| e.to_string())?;
    }
    let mut imported = 0;
    for row in rows
        .iter()
        .skip(1)
        .filter(|row| row.iter().any(|cell| !cell.trim().is_empty()))
    {
        let field = |position: usize| {
            row.get(indices[position])
                .map(String::as_str)
                .unwrap_or("")
                .trim()
        };
        let request_id = Uuid::parse_str(field(0)).map_err(|e| e.to_string())?;
        let category_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM badge_categories WHERE badge_sheet_id = $1 AND name = $2",
        )
        .bind(sheet_id)
        .bind(field(1))
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Historical Request ID {request_id} has an unknown category"))?;
        let source = if field(8).is_empty() {
            "unknown"
        } else {
            field(8)
        };
        if !["manual", "replacement", "unknown"].contains(&source) {
            return Err(format!(
                "Historical Request ID {request_id} has an unknown source"
            ));
        }
        let nullable =
            |position: usize| (!field(position).is_empty()).then(|| field(position).to_owned());
        let result = sqlx::query("INSERT INTO badge_requests (id, badge_sheet_id, source, category_id, number, name, surname, univ, team, status, observed_status, observed_at, created_by_name, contest_name_snapshot, historical) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$10,now(),$11,$12,TRUE) ON CONFLICT (id) DO NOTHING")
            .bind(request_id).bind(sheet_id).bind(source).bind(category_id)
            .bind(nullable(2)).bind(nullable(3)).bind(nullable(4)).bind(nullable(5)).bind(nullable(6))
            .bind(field(7)).bind(nullable(9)).bind(nullable(10))
            .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        if result.rows_affected() == 1 {
            imported += 1;
            sqlx::query("INSERT INTO badge_request_audit (id, badge_request_id, action, after_state) VALUES ($1,$2,'historical_import',$3)")
                .bind(Uuid::new_v4()).bind(request_id).bind(json!({"status":field(7),"source":source,"historical":true}))
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
            sqlx::query("INSERT INTO badge_outbox (id, badge_request_id, state, desired_status, desired_version, delivered_version, last_delivered_status, last_delivered_at) VALUES ($1,$2,'delivered',$3,1,1,$3,now())")
                .bind(Uuid::new_v4()).bind(request_id).bind(field(7))
                .execute(&mut *tx).await.map_err(|e| e.to_string())?;
        }
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok((sheet_id, imported))
}

/// Upgrade the existing authorized TEST queue without replacing printable rows.
/// The digest makes the sheet snapshot reviewed in preview the one being changed.
pub async fn migrate_attribution_live(
    pool: &PgPool,
    spreadsheet_id: &str,
    allowed_id: &str,
    gid: i64,
    credential: &str,
    expected_digest: Option<&str>,
) -> Result<(String, usize, usize), String> {
    if spreadsheet_id != allowed_id || gid != 0 {
        return Err("Only the authorized TEST BADGES queue may be changed".into());
    }
    let (info, before) = sheets::read_tab(spreadsheet_id, allowed_id, gid, credential).await?;
    if info.title != "queue" {
        return Err("TEST BADGES gid 0 is not the queue tab".into());
    }
    let planned = plan(&before)?;
    if !planned.already_migrated {
        return Err("TEST BADGES Status migration must be complete first".into());
    }
    let headers = &before[0];
    let missing: Vec<String> = ["Last updated", "By whom"]
        .into_iter()
        .filter(|name| !headers.iter().any(|header| header == name))
        .map(str::to_owned)
        .collect();
    for name in ["Last updated", "By whom"] {
        if headers
            .iter()
            .filter(|header| header.as_str() == name)
            .count()
            > 1
        {
            return Err(format!("Duplicate BADGES column: {name}"));
        }
    }
    if expected_digest.is_none() {
        return Ok((planned.digest, planned.row_count, missing.len()));
    }
    if expected_digest != Some(planned.digest.as_str()) {
        return Err("TEST BADGES changed after preview; preview again".into());
    }
    let stored = sqlx::query(
        "SELECT id, column_mapping FROM badge_sheets WHERE spreadsheet_id = $1 AND sheet_gid = $2",
    )
    .bind(spreadsheet_id)
    .bind(gid)
    .fetch_one(pool)
    .await
    .map_err(|e| e.to_string())?;
    let old_mapping: Value = stored.get("column_mapping");
    let mut new_mapping = default_mapping();
    new_mapping["last_updated"] = json!("Last updated");
    new_mapping["by_whom"] = json!("By whom");
    if old_mapping != default_mapping() && old_mapping != new_mapping {
        return Err("Stored BADGES mapping differs from the TEST queue mapping".into());
    }
    let sheet_id: Uuid = stored.get("id");
    let imported = if old_mapping == default_mapping() {
        finalize_test_migration(pool, spreadsheet_id, allowed_id, gid, credential)
            .await?
            .1
    } else {
        0
    };
    for row in before
        .iter()
        .skip(1)
        .filter(|row| row.iter().any(|cell| !cell.is_empty()))
    {
        let request_id =
            Uuid::parse_str(&row[column(headers, &["Request ID"])?]).map_err(|e| e.to_string())?;
        let status: String = sqlx::query_scalar(
            "SELECT status FROM badge_requests WHERE id = $1 AND badge_sheet_id = $2",
        )
        .bind(request_id)
        .bind(sheet_id)
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
        let sheet_status = row
            .get(planned.status_column)
            .map(String::as_str)
            .unwrap_or("");
        if status != sheet_status {
            return Err("A BADGES status changed; reconcile before attribution migration".into());
        }
    }
    if !missing.is_empty() {
        let occupied: Vec<_> = before
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, row)| row.iter().any(|cell| !cell.trim().is_empty()))
            .map(|(index, _)| index)
            .collect();
        sheets::append_headers(
            spreadsheet_id,
            allowed_id,
            &HeaderAppend {
                gid,
                column_count: info.column_count,
                start_column: headers.len(),
                headers: &missing,
                checkbox_headers: &[],
                occupied_row_indices: &occupied,
            },
            credential,
        )
        .await?;
    }
    let (_, with_headers) = sheets::read_tab(spreadsheet_id, allowed_id, gid, credential).await?;
    for (old, current) in before.iter().zip(&with_headers) {
        for index in 0..headers.len() {
            if old.get(index) != current.get(index) {
                return Err("TEST BADGES existing cells changed during migration".into());
            }
        }
    }
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("UPDATE badge_sheets SET column_mapping = $2, mapping_version = mapping_version + 1, last_checked_at = now() WHERE id = $1 AND column_mapping <> $2")
        .bind(sheet_id).bind(&new_mapping).execute(&mut *tx).await.map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    crate::badge_outbox::poll_google(pool, allowed_id, credential).await?;
    let (_, after) = sheets::read_tab(spreadsheet_id, allowed_id, gid, credential).await?;
    if after.len() != before.len() {
        return Err("TEST BADGES row count changed during migration".into());
    }
    let updated = column(&after[0], &["Last updated"])?;
    let author = column(&after[0], &["By whom"])?;
    for (old, current) in before.iter().skip(1).zip(after.iter().skip(1)) {
        if old
            .iter()
            .enumerate()
            .any(|(index, cell)| current.get(index) != Some(cell))
            || current.get(updated).is_none_or(String::is_empty)
            || current.get(author).is_none_or(String::is_empty)
        {
            return Err("TEST BADGES attribution could not be verified".into());
        }
    }
    Ok((planned.digest, planned.row_count, imported))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_rules_replace_shifted_status_rules_without_touching_other_columns() {
        let categories = vec![("Staff".to_owned(), "#3DBB6B".to_owned())];
        let old_status = json!({"ranges":[{"sheetId":7,"startRowIndex":2,
            "startColumnIndex":7,"endColumnIndex":8}],"booleanRule":{
            "condition":{"type":"TEXT_EQ","values":[{"userEnteredValue":"Printed"}]},
            "format":{"backgroundColor":color("#C9DAF8")}}});
        let other = json!({"ranges":[{"sheetId":7,"startRowIndex":1,
            "startColumnIndex":5,"endColumnIndex":6}],"booleanRule":{
            "condition":{"type":"TEXT_EQ","values":[{"userEnteredValue":"kept"}]},
            "format":{"backgroundColor":color("#FFFFFF")}}});
        let requests = queue_rule_requests(7, 1, 7, &categories, &[old_status, other]);
        assert_eq!(
            requests[0]["setDataValidation"]["range"]["startRowIndex"],
            1
        );
        assert_eq!(
            requests[1]["setDataValidation"]["range"]["startRowIndex"],
            1
        );
        assert_eq!(
            requests[0]["setDataValidation"]["rule"]["condition"]["values"],
            json!([{"userEnteredValue":"Staff"}])
        );
        assert_eq!(
            requests[1]["setDataValidation"]["rule"]["condition"]["values"],
            json!(
                TARGET_STATUSES
                    .iter()
                    .map(|status| json!({"userEnteredValue":status}))
                    .collect::<Vec<_>>()
            )
        );
        assert!(
            requests
                .iter()
                .any(|request| request["deleteConditionalFormatRule"]["index"] == 0)
        );
        assert!(
            !requests
                .iter()
                .any(|request| request["deleteConditionalFormatRule"]["index"] == 1)
        );
        assert_eq!(
            requests
                .iter()
                .filter(|request| request.get("addConditionalFormatRule").is_some())
                .count(),
            1 + STATUS_COLORS.len()
        );
        for request in requests
            .iter()
            .filter(|request| request.get("addConditionalFormatRule").is_some())
        {
            let range = &request["addConditionalFormatRule"]["rule"]["ranges"][0];
            assert_eq!(range["startRowIndex"], 1);
            assert!(range.get("endRowIndex").is_none());
        }
    }

    #[test]
    fn appended_category_reaches_dropdown_and_conditional_colors() {
        let categories = vec![
            ("Staff".to_owned(), "#3DBB6B".to_owned()),
            ("New role".to_owned(), "#123456".to_owned()),
        ];
        let requests = queue_rule_requests(7, 1, 7, &categories, &[]);
        assert_eq!(
            requests[0]["setDataValidation"]["rule"]["condition"]["values"],
            json!([{"userEnteredValue":"Staff"},{"userEnteredValue":"New role"}])
        );
        let new_rule = requests.iter().find(|request|
            request.pointer("/addConditionalFormatRule/rule/booleanRule/condition/values/0/userEnteredValue")
                .and_then(Value::as_str) == Some("New role")).unwrap();
        assert_eq!(
            new_rule["addConditionalFormatRule"]["rule"]["booleanRule"]["format"]["backgroundColor"],
            color("#123456")
        );
    }

    #[test]
    fn status_validation_and_colors_cover_all_nine_values() {
        let requests = status_format_requests(0, 13, &[]).unwrap();
        let choices = requests[0]
            .pointer("/setDataValidation/rule/condition/values")
            .and_then(Value::as_array)
            .unwrap();
        let actual: Vec<_> = choices
            .iter()
            .map(|value| value["userEnteredValue"].as_str().unwrap())
            .collect();
        assert_eq!(actual, TARGET_STATUSES);
        assert_eq!(requests.len(), 1 + STATUS_COLORS.len());
        for (status, hex) in STATUS_COLORS {
            let rule = requests.iter().find(|request| request.pointer("/addConditionalFormatRule/rule/booleanRule/condition/values/0/userEnteredValue")
                .and_then(Value::as_str) == Some(status)).unwrap();
            let background = rule
                .pointer("/addConditionalFormatRule/rule/booleanRule/format/backgroundColor")
                .unwrap();
            assert!(same_rgb(Some(background), &color(hex)));
        }
    }

    #[test]
    fn migration_preserves_legacy_values_and_rejects_ambiguous_rows() {
        let headers = [
            "Request ID",
            "Category",
            "Number",
            "Name",
            "Surname",
            "Univ",
            "Team",
            "Printed",
            "Cancelled",
            "Revision",
            "Source",
            "Created by",
            "Contest",
        ]
        .map(str::to_owned)
        .to_vec();
        let mut rows = vec![
            headers,
            vec![
                Uuid::new_v4().to_string(),
                "Guest".into(),
                "007".into(),
                "".into(),
                "".into(),
                "".into(),
                "".into(),
                "TRUE".into(),
                "FALSE".into(),
                "1".into(),
                "manual".into(),
                "Test".into(),
                "".into(),
            ],
        ];
        let planned = plan(&rows).unwrap();
        assert_eq!(planned.status_cells, vec![(2, "Printed".to_owned())]);
        assert_eq!(planned.status_column, 13);
        rows[1][8] = "TRUE".into();
        assert!(plan(&rows).unwrap_err().contains("both"));
        rows[1][8] = "FALSE".into();
        rows[0][7] = "Legacy Printed".into();
        rows[0][8] = "Legacy Cancelled".into();
        rows[0][9] = "Legacy Revision".into();
        rows[0].push("Status".into());
        rows[1].push("Printed".into());
        assert!(plan(&rows).unwrap().already_migrated);
        assert!(plan(&rows).unwrap().status_cells.is_empty());
    }
}
