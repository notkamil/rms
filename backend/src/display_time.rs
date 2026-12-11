//! One installation-wide fixed display offset; stored event instants remain UTC.
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use time::{OffsetDateTime, UtcOffset, format_description};
use uuid::Uuid;

use crate::admin_auth::{self, AuthState};
use crate::{
    admin_config::BadgeMapping,
    checkin_outbox::{self, CheckinProjection},
    import::ColumnMapping,
    sheets,
};

pub const INITIAL_OFFSET_MINUTES: i32 = 180;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct DisplayTimeConfig {
    pub offset_minutes: i32,
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

fn error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<ErrorBody>) {
    (
        status,
        Json(ErrorBody {
            error: message.into(),
        }),
    )
}

pub fn valid_offset(minutes: i32) -> bool {
    (-720..=840).contains(&minutes) && minutes % 15 == 0
}

pub fn label(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let abs = minutes.abs();
    if abs % 60 == 0 {
        format!("UTC{sign}{}", abs / 60)
    } else {
        format!("UTC{sign}{}:{:02}", abs / 60, abs % 60)
    }
}

pub fn format_iso(utc: &str, minutes: i32) -> Result<String, String> {
    if !valid_offset(minutes) {
        return Err("Invalid display offset".into());
    }
    let instant = OffsetDateTime::parse(utc, &format_description::well_known::Rfc3339)
        .map_err(|_| "Invalid UTC instant")?;
    let offset =
        UtcOffset::from_whole_seconds(minutes * 60).map_err(|_| "Invalid display offset")?;
    let pattern = format_description::parse_borrowed::<1>(
        "[day].[month].[year repr:last_two] [hour]:[minute]:[second]",
    )
    .map_err(|_| "Invalid display time pattern")?;
    // The final accepted UTC millisecond can fall in local year 10000.
    let local = instant
        .checked_to_offset(offset)
        .ok_or("Local display time out of range")?
        .format(&pattern)
        .map_err(|_| "Display time format failed")?;
    Ok(format!("{local} {}", label(minutes)))
}

pub async fn current(pool: &PgPool) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT offset_minutes FROM display_time_settings WHERE id = TRUE")
        .fetch_one(pool)
        .await
}

fn column(headers: &[String], name: &str) -> Result<usize, String> {
    let found: Vec<_> = headers
        .iter()
        .enumerate()
        .filter(|(_, value)| value == &name)
        .map(|(index, _)| index)
        .collect();
    match found.as_slice() {
        [index] => Ok(*index),
        _ => Err(format!("Missing or duplicate Sheets column {name:?}")),
    }
}

fn a1_column(mut index: usize) -> String {
    let mut label = String::new();
    loop {
        label.insert(0, (b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    label
}

fn rebased_checkin_projection(
    baseline: &CheckinProjection,
    observed: &CheckinProjection,
    shown_time: &str,
) -> Option<CheckinProjection> {
    let mut expected = baseline.clone();
    if let Some((updated, _)) = expected.metadata.as_mut() {
        *updated = shown_time.to_owned();
    }
    (observed == baseline || observed == &expected).then_some(expected)
}

async fn refresh_checkin_rows(
    state: &AuthState,
    minutes: i32,
    allowed: &str,
    credential: &str,
) -> Result<(), String> {
    let bindings = sqlx::query(
        "SELECT contest_id, spreadsheet_id, sheet_gid, column_mapping FROM checkin_bindings",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|e| e.to_string())?;
    for binding in bindings {
        let spreadsheet_id: String = binding.get("spreadsheet_id");
        if spreadsheet_id != allowed {
            return Err("CHECK-IN binding is outside the authorized test sheet".into());
        }
        let contest_id: Uuid = binding.get("contest_id");
        let gid: i64 = binding.get("sheet_gid");
        let mapping: ColumnMapping = serde_json::from_value(binding.get("column_mapping"))
            .map_err(|e| format!("Invalid CHECK-IN mapping: {e}"))?;
        let Some(updated_header) = mapping.last_updated.as_deref() else {
            continue;
        };
        let (tab, rows) = sheets::read_tab(&spreadsheet_id, allowed, gid, credential).await?;
        let headers = rows.first().ok_or("CHECK-IN header row missing")?;
        let number_col = column(headers, &mapping.number)?;
        let updated_col = column(headers, updated_header)?;
        let sources = sqlx::query("SELECT t.id, t.number, r.id IS NOT NULL AS registered, to_char(COALESCE(r.updated_at, t.initial_row_updated_at, t.created_at) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS utc, o.id AS outbox_id, o.state AS outbox_state, o.desired_version, o.delivered_version, o.last_delivered_projection FROM teams t LEFT JOIN registrations r ON r.team_id = t.id LEFT JOIN sheets_outbox o ON o.team_id = t.id WHERE t.contest_id = $1")
            .bind(contest_id).fetch_all(&state.pool).await.map_err(|e| e.to_string())?;
        let by_number: HashMap<String, _> = sources
            .into_iter()
            .map(|row| {
                (
                    row.get("number"),
                    (
                        row.get::<Uuid, _>("id"),
                        row.get::<bool, _>("registered"),
                        row.get::<String, _>("utc"),
                        row.get::<Option<Uuid>, _>("outbox_id"),
                        row.get::<Option<String>, _>("outbox_state"),
                        row.get::<Option<i64>, _>("desired_version"),
                        row.get::<Option<i64>, _>("delivered_version"),
                        row.get::<Option<serde_json::Value>, _>("last_delivered_projection"),
                    ),
                )
            })
            .collect();
        let mut seen = HashSet::new();
        let mut cells = Vec::new();
        let mut fingerprint_updates = Vec::new();
        for (index, row) in rows.iter().enumerate().skip(1) {
            if row.iter().all(String::is_empty) {
                continue;
            }
            let number = row
                .get(number_col)
                .ok_or("CHECK-IN row has no team number")?;
            if !seen.insert(number.clone()) {
                return Err(format!("Duplicate CHECK-IN team {number}"));
            }
            let (
                team_id,
                registered,
                db_utc,
                outbox_id,
                outbox_state,
                desired_version,
                delivered_version,
                baseline_json,
            ) = by_number
                .get(number)
                .ok_or_else(|| format!("Unknown CHECK-IN team {number}"))?;
            let existing = row.get(updated_col).map(String::as_str).unwrap_or("");
            let utc = if !registered
                && OffsetDateTime::parse(existing, &format_description::well_known::Rfc3339).is_ok()
            {
                sqlx::query(
                    "UPDATE teams SET initial_row_updated_at = $2::timestamptz WHERE id = $1",
                )
                .bind(team_id)
                .bind(existing)
                .execute(&state.pool)
                .await
                .map_err(|e| e.to_string())?;
                existing
            } else {
                db_utc
            };
            let shown = format_iso(utc, minutes)?;
            if *registered {
                let Some((outbox_id, baseline_json)) = outbox_id.zip(baseline_json.as_ref()) else {
                    continue;
                };
                if outbox_state.as_deref() != Some("delivered")
                    || desired_version != delivered_version
                {
                    continue;
                }
                let baseline: CheckinProjection = serde_json::from_value(baseline_json.clone())
                    .map_err(|e| format!("Invalid confirmed CHECK-IN projection: {e}"))?;
                let observed = match checkin_outbox::find_projection(&rows, &mapping, number) {
                    Ok(projection) => projection,
                    Err(_) => continue,
                };
                // Only a fully confirmed row is eligible. An unrelated manual edit
                // remains visible to reconciliation instead of being overwritten.
                let Some(expected) = rebased_checkin_projection(&baseline, &observed, &shown)
                else {
                    continue;
                };
                if observed != expected {
                    fingerprint_updates.push((outbox_id, baseline, expected));
                } else if baseline != expected {
                    fingerprint_updates.push((outbox_id, baseline, expected));
                    continue;
                }
            }
            if shown != existing {
                cells.push((
                    format!(
                        "'{}'!{}{row_number}",
                        tab.title.replace('\'', "''"),
                        a1_column(updated_col),
                        row_number = index + 1
                    ),
                    serde_json::json!(shown),
                ));
            }
        }
        if !cells.is_empty() {
            sheets::write_cells(&spreadsheet_id, allowed, &cells, credential).await?;
        }
        if !fingerprint_updates.is_empty() {
            let (_, verified_rows) =
                sheets::read_tab(&spreadsheet_id, allowed, gid, credential).await?;
            for (outbox_id, baseline, expected) in fingerprint_updates {
                let number: String = sqlx::query_scalar("SELECT t.number FROM sheets_outbox o JOIN teams t ON t.id = o.team_id WHERE o.id = $1")
                    .bind(outbox_id).fetch_one(&state.pool).await.map_err(|e| e.to_string())?;
                if checkin_outbox::find_projection(&verified_rows, &mapping, &number)
                    .ok()
                    .as_ref()
                    != Some(&expected)
                {
                    continue;
                }
                sqlx::query("UPDATE sheets_outbox SET last_delivered_projection = $2, last_delivered_at = now(), updated_at = now() WHERE id = $1 AND state = 'delivered' AND desired_version = delivered_version AND last_delivered_projection = $3")
                    .bind(outbox_id)
                    .bind(serde_json::to_value(expected).map_err(|e| e.to_string())?)
                    .bind(serde_json::to_value(baseline).map_err(|e| e.to_string())?)
                    .execute(&state.pool).await.map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn badge_time_refresh_allowed(
    sheet_status: &str,
    intended_status: &str,
    observed_status: Option<&str>,
    outbox_state: &str,
    desired_version: i64,
    delivered_version: i64,
) -> bool {
    outbox_state == "delivered"
        && desired_version == delivered_version
        && sheet_status == intended_status
        && Some(sheet_status) == observed_status
}

async fn refresh_badge_rows(
    state: &AuthState,
    minutes: i32,
    allowed: &str,
    credential: &str,
) -> Result<(), String> {
    let bindings =
        sqlx::query("SELECT id, spreadsheet_id, sheet_gid, column_mapping FROM badge_sheets")
            .fetch_all(&state.pool)
            .await
            .map_err(|e| e.to_string())?;
    for binding in bindings {
        let spreadsheet_id: String = binding.get("spreadsheet_id");
        if spreadsheet_id != allowed {
            return Err("BADGES binding is outside the authorized test sheet".into());
        }
        let sheet_id: Uuid = binding.get("id");
        let gid: i64 = binding.get("sheet_gid");
        let mapping: BadgeMapping = serde_json::from_value(binding.get("column_mapping"))
            .map_err(|e| format!("Invalid BADGES mapping: {e}"))?;
        let Some(updated_header) = mapping.last_updated.as_deref() else {
            continue;
        };
        let (tab, rows) = sheets::read_tab(&spreadsheet_id, allowed, gid, credential).await?;
        let headers = rows.first().ok_or("BADGES header row missing")?;
        let id_col = column(headers, &mapping.request_id)?;
        let status_col = column(headers, &mapping.status)?;
        let updated_col = column(headers, updated_header)?;
        let sources = sqlx::query("SELECT r.id, r.status AS intended_status, r.observed_status, o.state AS outbox_state, o.desired_version, o.delivered_version, to_char(r.row_updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS utc FROM badge_requests r JOIN badge_outbox o ON o.badge_request_id = r.id WHERE r.badge_sheet_id = $1")
            .bind(sheet_id).fetch_all(&state.pool).await.map_err(|e| e.to_string())?;
        let by_id: HashMap<Uuid, _> = sources
            .into_iter()
            .map(|row| {
                (
                    row.get("id"),
                    (
                        row.get::<String, _>("utc"),
                        row.get::<String, _>("intended_status"),
                        row.get::<Option<String>, _>("observed_status"),
                        row.get::<String, _>("outbox_state"),
                        row.get::<i64, _>("desired_version"),
                        row.get::<i64, _>("delivered_version"),
                    ),
                )
            })
            .collect();
        let mut seen = HashSet::new();
        let mut cells = Vec::new();
        for (index, row) in rows.iter().enumerate().skip(1) {
            let Some(raw_id) = row.get(id_col) else {
                continue;
            };
            let Ok(request_id) = Uuid::parse_str(raw_id) else {
                continue;
            };
            if !seen.insert(request_id) {
                return Err(format!("Duplicate BADGES Request ID {request_id}"));
            }
            let Some((utc, intended_status, observed_status, outbox_state, desired, delivered)) =
                by_id.get(&request_id)
            else {
                continue;
            };
            let sheet_status = row.get(status_col).map(String::as_str).unwrap_or("");
            // A manual Status edit or unfinished phone action belongs to reconciliation.
            // Changing its metadata here could make that action look delivered.
            if !badge_time_refresh_allowed(
                sheet_status,
                intended_status,
                observed_status.as_deref(),
                outbox_state,
                *desired,
                *delivered,
            ) {
                continue;
            }
            let shown = format_iso(utc, minutes)?;
            if row.get(updated_col).map(String::as_str) != Some(shown.as_str()) {
                cells.push((
                    format!(
                        "'{}'!{}{row_number}",
                        tab.title.replace('\'', "''"),
                        a1_column(updated_col),
                        row_number = index + 1
                    ),
                    serde_json::json!(shown),
                ));
            }
        }
        if !cells.is_empty() {
            sheets::write_cells(&spreadsheet_id, allowed, &cells, credential).await?;
        }
    }
    Ok(())
}

async fn refresh_test_sheets(state: &AuthState, minutes: i32) -> Result<(), String> {
    let checkin_count: i64 = sqlx::query_scalar("SELECT count(*) FROM checkin_bindings")
        .fetch_one(&state.pool)
        .await
        .map_err(|e| e.to_string())?;
    let badge_count: i64 = sqlx::query_scalar("SELECT count(*) FROM badge_sheets")
        .fetch_one(&state.pool)
        .await
        .map_err(|e| e.to_string())?;
    if checkin_count == 0 && badge_count == 0 {
        return Ok(());
    }
    let credential = state
        .config
        .service_account_file
        .as_deref()
        .ok_or("Service account is not configured")?;
    if state.config.allow_unlisted_spreadsheets {
        let checkin_ids: Vec<String> =
            sqlx::query_scalar("SELECT spreadsheet_id FROM checkin_bindings")
                .fetch_all(&state.pool)
                .await
                .map_err(|e| e.to_string())?;
        for id in checkin_ids {
            refresh_checkin_rows(state, minutes, &id, credential).await?;
        }
        let badge_ids: Vec<String> = sqlx::query_scalar("SELECT spreadsheet_id FROM badge_sheets")
            .fetch_all(&state.pool)
            .await
            .map_err(|e| e.to_string())?;
        for id in badge_ids {
            refresh_badge_rows(state, minutes, &id, credential).await?;
        }
        return Ok(());
    }
    if checkin_count > 0 {
        let allowed = state
            .config
            .checkin_test_id
            .as_deref()
            .ok_or("TEST CHECK-IN is not configured")?;
        refresh_checkin_rows(state, minutes, allowed, credential).await?;
    }
    if badge_count > 0 {
        let allowed = state
            .config
            .badges_test_id
            .as_deref()
            .ok_or("TEST BADGES is not configured")?;
        refresh_badge_rows(state, minutes, allowed, credential).await?;
    }
    Ok(())
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/display-time", get(read))
        .route("/api/admin/display-time", get(admin_read).post(update))
}

async fn read(State(state): State<AuthState>) -> Result<Json<DisplayTimeConfig>, StatusCode> {
    Ok(Json(DisplayTimeConfig {
        offset_minutes: current(&state.pool)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?,
    }))
}

async fn admin_read(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> Result<Json<DisplayTimeConfig>, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    read(State(state)).await
}

async fn update(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<DisplayTimeConfig>,
) -> Result<Json<DisplayTimeConfig>, (StatusCode, Json<ErrorBody>)> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(|status| error(status, "Admin access required"))?;
    if !valid_offset(request.offset_minutes) {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Offset must be a 15-minute step from UTC-12 to UTC+14",
        ));
    }
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Database unavailable"))?;
    let before: i32 = sqlx::query_scalar(
        "SELECT offset_minutes FROM display_time_settings WHERE id = TRUE FOR UPDATE",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Display setting unavailable",
        )
    })?;
    if before != request.offset_minutes {
        sqlx::query("UPDATE display_time_settings SET offset_minutes = $1, updated_by = $2, updated_at = now() WHERE id = TRUE")
            .bind(request.offset_minutes).bind(session.admin.id).execute(&mut *tx).await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Display setting update failed"))?;
        sqlx::query("INSERT INTO display_time_audit (id, actor_id, before_minutes, after_minutes) VALUES ($1,$2,$3,$4)")
            .bind(Uuid::new_v4()).bind(session.admin.id).bind(before).bind(request.offset_minutes)
            .execute(&mut *tx).await.map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Display setting audit failed"))?;
    }
    tx.commit().await.map_err(|_| {
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Display setting commit failed",
        )
    })?;
    refresh_test_sheets(&state, request.offset_minutes)
        .await
        .map_err(|message| error(StatusCode::BAD_GATEWAY, message))?;
    Ok(Json(request))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_refresh_rebases_only_a_confirmed_checkin_row() {
        let baseline = CheckinProjection {
            status: "REGISTRED".into(),
            comment: String::new(),
            materials: vec![("pack".into(), "FALSE".into())],
            metadata: Some(("29.11.26 14:00:00 UTC+3".into(), "Alex#0042".into())),
        };
        let shown = "29.11.26 15:00:00 UTC+4";
        let expected = rebased_checkin_projection(&baseline, &baseline, shown).unwrap();
        assert_eq!(expected.metadata.as_ref().unwrap().0, shown);
        assert_eq!(
            rebased_checkin_projection(&baseline, &expected, shown),
            Some(expected.clone())
        );
        let mut manually_changed = baseline.clone();
        manually_changed.comment = "Human edit".into();
        assert!(rebased_checkin_projection(&baseline, &manually_changed, shown).is_none());
        manually_changed = baseline.clone();
        manually_changed.metadata.as_mut().unwrap().1 = "sheets".into();
        assert!(rebased_checkin_projection(&baseline, &manually_changed, shown).is_none());
    }

    #[test]
    fn badge_offset_refresh_only_touches_confirmed_unchanged_status() {
        assert!(badge_time_refresh_allowed(
            "Printed",
            "Printed",
            Some("Printed"),
            "delivered",
            3,
            3
        ));
        for state in ["pending", "inflight", "blocked"] {
            assert!(!badge_time_refresh_allowed(
                "Printed",
                "Printed",
                Some("Printed"),
                state,
                4,
                3
            ));
        }
        assert!(!badge_time_refresh_allowed(
            "Printed",
            "Printed",
            Some("Printed"),
            "delivered",
            4,
            3
        ));
        assert!(!badge_time_refresh_allowed(
            "Handed out",
            "Printed",
            Some("Printed"),
            "delivered",
            3,
            3
        ));
        assert!(!badge_time_refresh_allowed(
            "Printed",
            "Printed",
            None,
            "delivered",
            3,
            3
        ));
    }

    #[test]
    fn latest_admission_instant_can_roll_into_year_10000_at_every_display_offset() {
        let latest = "9999-12-31T23:59:59.999Z";
        for minutes in (-720..=840).step_by(15) {
            let shown = format_iso(latest, minutes).unwrap();
            let date = if minutes > 0 { "01.01.00" } else { "31.12.99" };
            assert!(shown.starts_with(date), "{minutes}: {shown}");
        }
        assert_eq!(format_iso(latest, 180).unwrap(), "01.01.00 02:59:59 UTC+3");
        assert_eq!(format_iso(latest, 840).unwrap(), "01.01.00 13:59:59 UTC+14");
        assert_eq!(
            format_iso(latest, -720).unwrap(),
            "31.12.99 11:59:59 UTC-12"
        );
    }

    #[test]
    fn offset_format_is_fixed_and_preserves_the_absolute_instant() {
        let source = "2026-11-29T11:17:22.627Z";
        assert_eq!(format_iso(source, 180).unwrap(), "29.11.26 14:17:22 UTC+3");
        assert_eq!(
            format_iso(source, -210).unwrap(),
            "29.11.26 07:47:22 UTC-3:30"
        );
        assert_eq!(
            format_iso(source, 345).unwrap(),
            "29.11.26 17:02:22 UTC+5:45"
        );
        assert_eq!(format_iso(source, 0).unwrap(), "29.11.26 11:17:22 UTC+0");
        assert!(valid_offset(-720) && valid_offset(840));
        assert!(!valid_offset(-721) && !valid_offset(841) && !valid_offset(31));
        assert_eq!(source, "2026-11-29T11:17:22.627Z");
    }
}
