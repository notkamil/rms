//! Administrative configuration of contest and shared BADGES spreadsheets.
use std::collections::{HashMap, HashSet};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    import::{self, ColumnMapping, ImportConfig},
    sheets, team_store,
};

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ApiError>)>;
type SheetAccess<'a> = Result<(Option<&'a str>, &'a str), (StatusCode, Json<ApiError>)>;

#[derive(Serialize)]
pub(crate) struct ApiError {
    error: String,
}

fn fail(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

fn bad(message: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    fail(StatusCode::BAD_REQUEST, message)
}
fn conflict(message: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    fail(StatusCode::CONFLICT, message)
}
fn internal(error: impl std::fmt::Display) -> (StatusCode, Json<ApiError>) {
    fail(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}
fn auth(status: StatusCode) -> (StatusCode, Json<ApiError>) {
    fail(status, status.to_string())
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/admin/contests", get(list_contests))
        .route("/api/admin/contests/{id}/teams", get(list_contest_teams))
        .route("/api/admin/sheets/{kind}/tabs", get(list_tabs))
        .route("/api/admin/sheets/{kind}/sample", get(sample_tab))
        .route("/api/admin/contests/checkin/preview", post(preview_checkin))
        .route("/api/admin/contests/checkin/apply", post(apply_checkin))
        .route("/api/admin/contests/badges/preview", post(preview_badges))
        .route("/api/admin/contests/badges/apply", post(apply_badges))
        .route(
            "/api/admin/badges/connection/preview",
            post(preview_badge_system),
        )
        .route(
            "/api/admin/badges/connection/apply",
            post(apply_badge_system),
        )
        .route("/api/admin/badges/links", post(link_badges))
        .route("/api/admin/badges/links/{id}/remove", post(unlink_badges))
}

#[derive(Serialize)]
struct TeamFlags {
    admitted: bool,
    disqualified: bool,
    has_violation: bool,
}

#[derive(Serialize)]
struct AdminTeams {
    #[serde(flatten)]
    snapshot: team_store::ContestSnapshot,
    team_states: HashMap<Uuid, TeamFlags>,
}

async fn list_contest_teams(
    State(state): State<AuthState>,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> Result<(HeaderMap, Json<AdminTeams>), StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    // Registration and the admission filters must describe the same instant.
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let snapshot = team_store::snapshot_on(&mut tx, id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let team_states = sqlx::query(
        "SELECT team_id, admission_id IS NOT NULL AS admitted,
                disqualification_id IS NOT NULL AS disqualified, has_violation
         FROM team_action_state WHERE contest_id = $1",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .into_iter()
    .map(|row| {
        (
            row.get("team_id"),
            TeamFlags {
                admitted: row.get("admitted"),
                disqualified: row.get("disqualified"),
                has_violation: row.get("has_violation"),
            },
        )
    })
    .collect();
    tx.commit()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        response_headers,
        Json(AdminTeams {
            snapshot,
            team_states,
        }),
    ))
}

pub(crate) fn sheet_access<'a>(state: &'a AuthState, kind: &str) -> SheetAccess<'a> {
    let id = match kind {
        "checkin" => state.config.checkin_test_id.as_deref(),
        "badges" => state.config.badges_test_id.as_deref(),
        _ => return Err(bad("Unknown spreadsheet kind")),
    };
    if !state.config.allow_unlisted_spreadsheets && id.is_none() {
        return Err(fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "Test spreadsheet ID is not configured",
        ));
    }
    let credential = state
        .config
        .service_account_file
        .as_deref()
        .ok_or_else(|| {
            fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Service account file is not configured",
            )
        })?;
    if !std::path::Path::new(credential).is_file() {
        return Err(fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "Google credential is not configured",
        ));
    }
    Ok((
        if state.config.allow_unlisted_spreadsheets {
            None
        } else {
            id
        },
        credential,
    ))
}

pub(crate) fn configured_sheet_id(
    url: &str,
    allowed: Option<&str>,
) -> Result<String, (StatusCode, Json<ApiError>)> {
    match allowed {
        Some(allowed) => sheets::spreadsheet_id_from_url(url, allowed).map_err(bad),
        None => sheets::spreadsheet_id_from_url_unrestricted(url).map_err(bad),
    }
}

#[derive(Deserialize)]
struct SheetQuery {
    url: String,
    gid: Option<i64>,
}

#[derive(Serialize)]
struct Sample {
    sheet: sheets::SheetInfo,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

async fn list_tabs(
    State(state): State<AuthState>,
    Path(kind): Path<String>,
    Query(query): Query<SheetQuery>,
    headers: HeaderMap,
) -> ApiResult<Vec<sheets::SheetInfo>> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(auth)?;
    let (allowed, credential) = sheet_access(&state, &kind)?;
    let id = configured_sheet_id(&query.url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    Ok(Json(
        sheets::list_tabs(&id, allowed, credential)
            .await
            .map_err(bad)?,
    ))
}

async fn sample_tab(
    State(state): State<AuthState>,
    Path(kind): Path<String>,
    Query(query): Query<SheetQuery>,
    headers: HeaderMap,
) -> ApiResult<Sample> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(auth)?;
    let (allowed, credential) = sheet_access(&state, &kind)?;
    let id = configured_sheet_id(&query.url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    if kind == "checkin" {
        let protected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM checkin_bindings WHERE spreadsheet_id = $1 AND source_sheet_gid = $2)")
            .bind(&id).bind(query.gid).fetch_one(&state.pool).await.map_err(internal)?;
        if protected {
            return Err(conflict(
                "Initial source tab is no longer read after contest creation",
            ));
        }
    }
    let (sheet, rows) = sheets::read_tab(
        &id,
        allowed,
        query.gid.ok_or_else(|| bad("Select a sheet"))?,
        credential,
    )
    .await
    .map_err(bad)?;
    Ok(Json(Sample {
        sheet,
        headers: rows.first().cloned().unwrap_or_default(),
        rows: rows
            .into_iter()
            .skip(1)
            .filter(|row| row.iter().any(|v| !v.trim().is_empty()))
            .take(5)
            .collect(),
    }))
}

#[derive(Serialize)]
struct ContestView {
    id: Uuid,
    name: String,
    badge_sheet_id: Option<Uuid>,
    checkin_url: Option<String>,
    checkin_gid: Option<i64>,
    checkin_source_gid: Option<i64>,
    checkin_mapping: Option<ColumnMapping>,
    badge_url: Option<String>,
    badge_gid: Option<i64>,
    badge_mapping: Option<BadgeMapping>,
    replacement_badge_category: Option<String>,
    materials: Vec<String>,
}

async fn list_contests(
    State(state): State<AuthState>,
    headers: HeaderMap,
) -> ApiResult<Vec<ContestView>> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(auth)?;
    let rows = sqlx::query("SELECT c.id, c.name, c.badge_sheet_id, c.replacement_badge_category, cb.spreadsheet_url AS checkin_url, cb.sheet_gid AS checkin_gid, cb.source_sheet_gid AS checkin_source_gid, cb.column_mapping AS checkin_mapping, bs.spreadsheet_url AS badge_url, bs.sheet_gid AS badge_gid, bs.column_mapping AS badge_mapping FROM contests c LEFT JOIN checkin_bindings cb ON cb.contest_id = c.id LEFT JOIN badge_sheets bs ON bs.id = c.badge_sheet_id ORDER BY c.created_at, c.id")
        .fetch_all(&state.pool).await.map_err(internal)?;
    let mut result = Vec::new();
    for row in rows {
        let id: Uuid = row.get("id");
        let materials = sqlx::query_scalar("SELECT key FROM material_types WHERE contest_id = $1 AND is_enabled ORDER BY sort_order, key")
            .bind(id).fetch_all(&state.pool).await.map_err(internal)?;
        let checkin_mapping: Option<serde_json::Value> = row.get("checkin_mapping");
        let badge_mapping: Option<serde_json::Value> = row.get("badge_mapping");
        result.push(ContestView {
            id,
            name: row.get("name"),
            badge_sheet_id: row.get("badge_sheet_id"),
            checkin_url: row.get("checkin_url"),
            checkin_gid: row.get("checkin_gid"),
            checkin_source_gid: row.get("checkin_source_gid"),
            checkin_mapping: checkin_mapping
                .map(|v| serde_json::from_value(v).map_err(internal))
                .transpose()?,
            badge_url: row.get("badge_url"),
            badge_gid: row.get("badge_gid"),
            badge_mapping: badge_mapping
                .map(|v| serde_json::from_value(v).map_err(internal))
                .transpose()?,
            replacement_badge_category: row.get("replacement_badge_category"),
            materials,
        });
    }
    Ok(Json(result))
}

#[derive(Serialize)]
struct Preview {
    digest: String,
    row_count: usize,
    examples: Vec<Vec<String>>,
    missing_columns: Vec<String>,
    problems: Vec<String>,
    already_imported: bool,
    configuration_changed: bool,
}

#[derive(Deserialize)]
struct Apply<T> {
    config: T,
    digest: String,
    confirm_create_columns: bool,
    confirm_reconfiguration: bool,
    #[serde(default)]
    confirm_replace_target: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct CheckinSetup {
    contest_id: Uuid,
    contest_name: String,
    spreadsheet_url: String,
    source_sheet_gid: i64,
    existing_target_gid: Option<i64>,
    new_target_title: Option<String>,
    columns: ColumnMapping,
}

impl CheckinSetup {
    fn import_config(&self, target_gid: i64) -> ImportConfig {
        ImportConfig {
            contest_id: self.contest_id,
            contest_name: self.contest_name.clone(),
            spreadsheet_url: self.spreadsheet_url.clone(),
            sheet_gid: target_gid,
            source_sheet_gid: Some(self.source_sheet_gid),
            columns: self.columns.clone(),
        }
    }
}

fn digest<T: Serialize>(config: &T, rows: &[Vec<String>]) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(config, rows)).expect("serializable preview"))
    )
}

fn missing_headers(
    rows: &[Vec<String>],
    source: &[&str],
    output: &[&str],
) -> Result<(Vec<String>, usize), Vec<String>> {
    let headers = rows
        .first()
        .ok_or_else(|| vec!["Row 1: header row is missing".to_owned()])?;
    let mut errors = Vec::new();
    let mut used = HashSet::new();
    for name in source.iter().chain(output) {
        if name.trim().is_empty() {
            errors.push("Mapping has an empty header name".into());
            continue;
        }
        if !used.insert(*name) {
            errors.push(format!("Mapped header {name:?} is assigned more than once"));
        }
        let count = headers.iter().filter(|h| *h == name).count();
        if count > 1 {
            errors.push(format!("Row 1: mapped header {name:?} is duplicated"));
        }
        if source.contains(name) && count == 0 {
            errors.push(format!("Row 1: source header {name:?} is missing"));
        }
    }
    let missing: Vec<String> = output
        .iter()
        .filter(|h| !headers.iter().any(|existing| existing == **h))
        .map(|h| (*h).to_owned())
        .collect();
    let start = rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(headers.len());
    if start + missing.len() > 702 {
        errors.push("Sheet has more than 702 mapped columns".into());
    }
    if errors.is_empty() {
        Ok((missing, start))
    } else {
        Err(errors)
    }
}

pub(crate) fn checkin_columns(mapping: &ColumnMapping) -> (Vec<&str>, Vec<&str>) {
    let mut source = vec![
        mapping.number.as_str(),
        mapping.univ.as_str(),
        mapping.team.as_str(),
        mapping.con1.as_str(),
        mapping.con2.as_str(),
        mapping.con3.as_str(),
    ];
    if let Some(comment) = mapping.organizer_comment.as_deref() {
        source.push(comment);
    }
    let mut output = vec![
        mapping.registration_status.as_str(),
        mapping.registration_comment.as_str(),
    ];
    output.extend(mapping.material_columns.iter().map(String::as_str));
    if let Some(name) = &mapping.last_updated {
        output.push(name);
    }
    if let Some(name) = &mapping.by_whom {
        output.push(name);
    }
    (source, output)
}

#[cfg(test)]
fn virtual_headers(rows: &[Vec<String>], missing: &[String], start: usize) -> Vec<Vec<String>> {
    let mut copy = rows.to_vec();
    if let Some(header) = copy.first_mut() {
        header.resize(start, String::new());
        header.extend_from_slice(missing);
    }
    copy
}

#[cfg(test)]
fn checkin_preview(
    config: &ImportConfig,
    rows: &[Vec<String>],
) -> (Preview, Option<Vec<import::SourceTeam>>) {
    let (source, output) = checkin_columns(&config.columns);
    let mut preview = Preview {
        digest: digest(config, rows),
        row_count: 0,
        examples: Vec::new(),
        missing_columns: Vec::new(),
        problems: Vec::new(),
        already_imported: false,
        configuration_changed: false,
    };
    match missing_headers(rows, &source, &output) {
        Err(errors) => preview.problems = errors,
        Ok((missing, start)) => {
            let virtual_rows = virtual_headers(rows, &missing, start);
            preview.missing_columns = missing;
            match import::parse_rows(&virtual_rows, &config.columns) {
                Ok(teams) => {
                    preview.row_count = teams.len();
                    preview.examples = teams
                        .iter()
                        .take(5)
                        .map(|t| vec![t.number.clone(), t.univ.clone(), t.name.clone()])
                        .collect();
                    return (preview, Some(teams));
                }
                Err(errors) => preview.problems = errors,
            }
        }
    }
    (preview, None)
}

fn setup_checkin_preview(
    config: &CheckinSetup,
    rows: &[Vec<String>],
) -> (Preview, Option<Vec<import::SourceTeam>>) {
    let mut preview = Preview {
        digest: digest(config, rows),
        row_count: 0,
        examples: Vec::new(),
        missing_columns: Vec::new(),
        problems: Vec::new(),
        already_imported: false,
        configuration_changed: false,
    };
    if config
        .columns
        .last_updated
        .as_deref()
        .is_none_or(str::is_empty)
        || config.columns.by_whom.as_deref().is_none_or(str::is_empty)
    {
        preview
            .problems
            .push("Last updated and By whom columns are required".into());
        return (preview, None);
    }
    let (source, output) = checkin_columns(&config.columns);
    if let Err(errors) = missing_headers(rows, &source, &[]) {
        preview.problems = errors;
        return (preview, None);
    }
    let mut used = HashSet::new();
    for name in source.iter().chain(&output) {
        if !used.insert(*name) || name.trim().is_empty() {
            preview
                .problems
                .push(format!("Duplicate or empty CHECK-IN header {name:?}"));
        }
    }
    if source.len() + output.len() > 702 {
        preview
            .problems
            .push("CHECK-IN has too many columns".into());
    }
    if !preview.problems.is_empty() {
        return (preview, None);
    }
    let header = &rows[0];
    let indices: Vec<usize> = source
        .iter()
        .map(|name| {
            header
                .iter()
                .position(|column| column == name)
                .expect("validated source header")
        })
        .collect();
    let mut projected = vec![
        source
            .iter()
            .chain(&output)
            .map(|name| (*name).to_owned())
            .collect(),
    ];
    for row in rows.iter().skip(1) {
        let mut projected_row: Vec<String> = indices
            .iter()
            .map(|&index| row.get(index).cloned().unwrap_or_default())
            .collect();
        projected_row.extend((0..output.len()).map(|_| String::new()));
        projected.push(projected_row);
    }
    match import::parse_rows(&projected, &config.columns) {
        Ok(mut teams) => {
            for (index, team) in teams.iter_mut().enumerate() {
                team.row = index + 2;
            }
            preview.row_count = teams.len();
            preview.examples = teams
                .iter()
                .take(5)
                .map(|team| vec![team.number.clone(), team.univ.clone(), team.name.clone()])
                .collect();
            (preview, Some(teams))
        }
        Err(errors) => {
            preview.problems = errors;
            (preview, None)
        }
    }
}

async fn validate_target(
    config: &CheckinSetup,
    state: &AuthState,
    id: &str,
    allowed: &str,
    credential: &str,
    preview: &mut Preview,
) -> Result<(), (StatusCode, Json<ApiError>)> {
    let tabs = sheets::list_tabs(id, allowed, credential)
        .await
        .map_err(bad)?;
    let spreadsheet_bound: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM checkin_bindings WHERE spreadsheet_id = $1)",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await
    .map_err(internal)?;
    if spreadsheet_bound {
        preview
            .problems
            .push("CHECK-IN spreadsheet is already bound to a contest".into());
    }
    match (
        config.existing_target_gid,
        config.new_target_title.as_deref(),
    ) {
        (Some(gid), None)
            if gid != config.source_sheet_gid && tabs.iter().any(|tab| tab.gid == gid) =>
        {
            let bound: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM checkin_bindings WHERE spreadsheet_id = $1 AND (sheet_gid = $2 OR source_sheet_gid = $2))")
                .bind(id).bind(gid).fetch_one(&state.pool).await.map_err(internal)?;
            if bound {
                preview
                    .problems
                    .push("Target tab is already bound to a contest".into());
            }
        }
        (None, Some(title))
            if !title.trim().is_empty() && !tabs.iter().any(|tab| tab.title == title.trim()) => {}
        _ => preview
            .problems
            .push("Choose a distinct existing target tab or a new tab name".into()),
    }
    Ok(())
}

async fn preview_checkin(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(config): Json<CheckinSetup>,
) -> ApiResult<Preview> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(auth)?;
    let (allowed, credential) = sheet_access(&state, "checkin")?;
    let id = configured_sheet_id(&config.spreadsheet_url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    let initialized: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contests WHERE id = $1 OR id IN (SELECT contest_id FROM checkin_bindings WHERE spreadsheet_id = $2))")
        .bind(config.contest_id).bind(&id).fetch_one(&state.pool).await.map_err(internal)?;
    if initialized {
        return Err(conflict(
            "Contest or CHECK-IN spreadsheet is already initialized",
        ));
    }
    let (_, rows) = sheets::read_tab(&id, allowed, config.source_sheet_gid, credential)
        .await
        .map_err(bad)?;
    let (mut preview, teams) = setup_checkin_preview(&config, &rows);
    if let Some(teams) = teams {
        match team_store::import_teams(&state.pool, &config.import_config(0), &id, &teams, false)
            .await
        {
            Ok(_) => {}
            Err(error) => preview.problems.push(error),
        }
    }
    if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM contests WHERE id = $1)")
        .bind(config.contest_id)
        .fetch_one(&state.pool)
        .await
        .map_err(internal)?
    {
        preview
            .problems
            .push("Contest is already initialized; use a separate controlled migration".into());
    }
    validate_target(&config, &state, &id, allowed, credential, &mut preview).await?;
    Ok(Json(preview))
}

async fn apply_checkin(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<Apply<CheckinSetup>>,
) -> ApiResult<team_store::ImportSummary> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(auth)?;
    let (allowed, credential) = sheet_access(&state, "checkin")?;
    let config = &request.config;
    let id = configured_sheet_id(&config.spreadsheet_url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    let initialized: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contests WHERE id = $1 OR id IN (SELECT contest_id FROM checkin_bindings WHERE spreadsheet_id = $2))")
        .bind(config.contest_id).bind(&id).fetch_one(&state.pool).await.map_err(internal)?;
    if initialized {
        return Err(conflict(
            "Contest or CHECK-IN spreadsheet is already initialized",
        ));
    }
    let (_, rows) = sheets::read_tab(&id, allowed, config.source_sheet_gid, credential)
        .await
        .map_err(bad)?;
    let (mut preview, teams) = setup_checkin_preview(config, &rows);
    if request.digest != preview.digest {
        return Err(conflict("CHECK-IN changed after preview; preview again"));
    }
    if !preview.problems.is_empty() {
        return Err(bad(preview.problems.join("; ")));
    }
    let teams = teams.ok_or_else(|| bad("No valid teams"))?;
    validate_target(config, &state, &id, allowed, credential, &mut preview).await?;
    if !preview.problems.is_empty() {
        return Err(conflict(preview.problems.join("; ")));
    }
    if config.existing_target_gid.is_some() && !request.confirm_replace_target {
        return Err(conflict(
            "Confirm that the existing target tab will be cleared and rebuilt",
        ));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contests WHERE id = $1)")
        .bind(config.contest_id)
        .fetch_one(&state.pool)
        .await
        .map_err(internal)?;
    if exists {
        return Err(conflict("Contest is already initialized"));
    }
    team_store::import_teams(&state.pool, &config.import_config(0), &id, &teams, false)
        .await
        .map_err(conflict)?;
    let initial_time: String = sqlx::query_scalar(
        "SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')",
    )
    .fetch_one(&state.pool)
    .await
    .map_err(internal)?;
    let offset = crate::display_time::current(&state.pool)
        .await
        .map_err(internal)?;
    let initial_sheet_time =
        crate::display_time::format_iso(&initial_time, offset).map_err(internal)?;
    let setup_config = config.import_config(0);
    let target_gid = sheets::create_checkin_tab(
        &id,
        allowed,
        &sheets::CheckinTabSetup {
            source_gid: config.source_sheet_gid,
            existing_target_gid: config.existing_target_gid,
            new_title: config.new_target_title.as_deref(),
            config: &setup_config,
            teams: &teams,
            initial_time: &initial_sheet_time,
        },
        credential,
    )
    .await
    .map_err(bad)?;
    let final_config = config.import_config(target_gid);
    let (_, target_rows) = sheets::read_tab(&id, allowed, target_gid, credential)
        .await
        .map_err(bad)?;
    let (verified, verified_teams) = setup_checkin_preview(config, &target_rows);
    if !verified.problems.is_empty() || verified_teams.as_ref() != Some(&teams) {
        return Err(conflict(
            "Created CHECK-IN tab did not verify; inspect the test sheet before retrying",
        ));
    }
    let summary = team_store::import_teams_with_actor(
        &state.pool,
        &final_config,
        &id,
        &teams,
        true,
        Some(session.admin.id),
    )
    .await
    .map_err(conflict)?;
    sqlx::query("UPDATE teams SET initial_row_updated_at = $1::timestamptz WHERE contest_id = $2")
        .bind(&initial_time)
        .bind(config.contest_id)
        .execute(&state.pool)
        .await
        .map_err(internal)?;
    Ok(Json(summary))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BadgeMapping {
    pub request_id: String,
    pub category: String,
    pub number: String,
    pub name: String,
    pub surname: String,
    pub univ: String,
    pub team: String,
    pub status: String,
    pub source: String,
    pub created_by: String,
    pub contest: String,
    #[serde(default)]
    pub last_updated: Option<String>,
    #[serde(default)]
    pub by_whom: Option<String>,
}

impl BadgeMapping {
    fn columns(&self) -> Vec<&str> {
        let mut columns: Vec<&str> = vec![
            &self.request_id,
            &self.category,
            &self.number,
            &self.name,
            &self.surname,
            &self.univ,
            &self.team,
            &self.status,
            &self.source,
            &self.created_by,
            &self.contest,
        ];
        columns.extend(self.last_updated.iter().map(String::as_str));
        columns.extend(self.by_whom.iter().map(String::as_str));
        columns
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct BadgeConfig {
    contest_id: Uuid,
    spreadsheet_url: String,
    sheet_gid: i64,
    columns: BadgeMapping,
    replacement_badge_category: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct BadgeSystemSetup {
    spreadsheet_url: String,
    sheet_gid: i64,
    columns: BadgeMapping,
    categories: Vec<crate::badge_catalog::CategoryConfig>,
}

impl BadgeSystemSetup {
    fn preview_config(&self) -> BadgeConfig {
        BadgeConfig {
            contest_id: Uuid::nil(),
            spreadsheet_url: self.spreadsheet_url.clone(),
            sheet_gid: self.sheet_gid,
            columns: self.columns.clone(),
            replacement_badge_category: None,
        }
    }
}

fn validate_initial_categories(
    config: &mut BadgeSystemSetup,
) -> Result<(), (StatusCode, Json<ApiError>)> {
    crate::badge_catalog::validate(&mut config.categories).map_err(bad)?;
    for (index, category) in config.categories.iter().enumerate() {
        if category.sort_order != index as i32 {
            return Err(bad("Badge category order must start at zero without gaps"));
        }
    }
    Ok(())
}

async fn preview_badge_system(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(mut config): Json<BadgeSystemSetup>,
) -> ApiResult<Preview> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(auth)?;
    validate_initial_categories(&mut config)?;
    let (allowed, credential) = sheet_access(&state, "badges")?;
    let id = configured_sheet_id(&config.spreadsheet_url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    let (_, rows) = sheets::read_tab(&id, allowed, config.sheet_gid, credential)
        .await
        .map_err(bad)?;
    let names: Vec<_> = config
        .categories
        .iter()
        .map(|category| category.name.as_str())
        .collect();
    let mut preview = badge_preview(&config.preview_config(), &rows, &names);
    preview.digest = digest(&config, &rows);
    if preview.row_count > 0 {
        preview
            .problems
            .push("Initial BADGES connection requires an empty request table".into());
    }
    let connected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM badge_sheets)")
        .fetch_one(&state.pool)
        .await
        .map_err(internal)?;
    if connected {
        preview
            .problems
            .push("Badge spreadsheet is already connected".into());
    }
    Ok(Json(preview))
}

async fn apply_badge_system(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<Apply<BadgeSystemSetup>>,
) -> ApiResult<Uuid> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(auth)?;
    let mut config = request.config;
    validate_initial_categories(&mut config)?;
    let (allowed, credential) = sheet_access(&state, "badges")?;
    let id = configured_sheet_id(&config.spreadsheet_url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    let connected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM badge_sheets)")
        .fetch_one(&state.pool)
        .await
        .map_err(internal)?;
    if connected {
        return Err(conflict("Badge spreadsheet is already connected"));
    }
    let (info, rows) = sheets::read_tab(&id, allowed, config.sheet_gid, credential)
        .await
        .map_err(bad)?;
    let names: Vec<_> = config
        .categories
        .iter()
        .map(|category| category.name.as_str())
        .collect();
    let preview = badge_preview(&config.preview_config(), &rows, &names);
    if request.digest != digest(&config, &rows) {
        return Err(conflict("BADGES changed after preview; preview again"));
    }
    if !preview.problems.is_empty() || preview.row_count > 0 {
        return Err(bad("BADGES table is not empty or its mapping is invalid"));
    }
    if !preview.missing_columns.is_empty() {
        if !request.confirm_create_columns {
            return Err(conflict("Confirm creation of missing columns"));
        }
        let rows_for_headers = if rows.is_empty() {
            vec![Vec::new()]
        } else {
            rows.clone()
        };
        let (_, start) = missing_headers(&rows_for_headers, &[], &config.columns.columns())
            .map_err(|errors| bad(errors.join("; ")))?;
        sheets::append_headers(
            &id,
            allowed,
            &sheets::HeaderAppend {
                gid: config.sheet_gid,
                column_count: info.column_count,
                start_column: start,
                headers: &preview.missing_columns,
                checkbox_headers: &[],
                occupied_row_indices: &[],
            },
            credential,
        )
        .await
        .map_err(bad)?;
        let (_, updated_rows) = sheets::read_tab(&id, allowed, config.sheet_gid, credential)
            .await
            .map_err(bad)?;
        let updated_preview = badge_preview(&config.preview_config(), &updated_rows, &names);
        if !updated_preview.problems.is_empty()
            || !updated_preview.missing_columns.is_empty()
            || updated_preview.row_count > 0
        {
            return Err(conflict(
                "BADGES changed while creating headers; preview again",
            ));
        }
    }
    let catalog: Vec<_> = config
        .categories
        .iter()
        .map(|category| (category.name.clone(), category.color_hex.clone()))
        .collect();
    crate::badge_sheet_migration::ensure_queue_rules(
        &id,
        allowed,
        config.sheet_gid,
        &config.columns.category,
        &config.columns.status,
        &catalog,
        credential,
    )
    .await
    .map_err(bad)?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    sqlx::query("SELECT pg_advisory_xact_lock(128531)")
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    let connected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM badge_sheets)")
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
    if connected {
        return Err(conflict("Badge spreadsheet is already connected"));
    }
    let sheet_id = Uuid::new_v4();
    sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping, last_checked_at) VALUES ($1,$2,$3,$4,$5,now())")
        .bind(sheet_id).bind(&id).bind(config.sheet_gid).bind(&config.spreadsheet_url)
        .bind(serde_json::to_value(&config.columns).map_err(internal)?)
        .execute(&mut *tx).await.map_err(internal)?;
    for category in &config.categories {
        sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order) VALUES ($1,$2,$3,$4,$5)")
            .bind(category.id).bind(sheet_id).bind(&category.name).bind(&category.color_hex)
            .bind(category.sort_order).execute(&mut *tx).await.map_err(internal)?;
    }
    sqlx::query("INSERT INTO badge_setup_audit (id, badge_sheet_id, actor_id, after_json) VALUES ($1,$2,$3,$4)")
        .bind(Uuid::new_v4()).bind(sheet_id).bind(session.admin.id)
        .bind(serde_json::to_value(&config).map_err(internal)?)
        .execute(&mut *tx).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(sheet_id))
}

async fn badge_categories(
    state: &AuthState,
    spreadsheet_id: &str,
) -> Result<Vec<(String, String)>, (StatusCode, Json<ApiError>)> {
    let current = sqlx::query("SELECT c.name, c.color_hex FROM badge_categories c JOIN badge_sheets s ON s.id = c.badge_sheet_id WHERE s.spreadsheet_id = $1 ORDER BY c.sort_order, c.name")
        .bind(spreadsheet_id).fetch_all(&state.pool).await.map_err(internal)?;
    if current.is_empty() {
        Ok(crate::badge_sheet_migration::DEFAULT_CATEGORIES
            .iter()
            .map(|(name, color)| ((*name).to_owned(), (*color).to_owned()))
            .collect())
    } else {
        Ok(current
            .into_iter()
            .map(|row| (row.get("name"), row.get("color_hex")))
            .collect())
    }
}

async fn badge_change_state(
    state: &AuthState,
    config: &BadgeConfig,
    spreadsheet_id: &str,
) -> Result<(bool, bool), (StatusCode, Json<ApiError>)> {
    let row = sqlx::query("SELECT c.badge_sheet_id, c.replacement_badge_category, bs.spreadsheet_id, bs.sheet_gid, bs.column_mapping FROM contests c LEFT JOIN badge_sheets bs ON bs.id = c.badge_sheet_id WHERE c.id = $1")
        .bind(config.contest_id).fetch_optional(&state.pool).await.map_err(internal)?
        .ok_or_else(|| bad("Configure CHECK-IN before BADGES"))?;
    let current_id: Option<Uuid> = row.get("badge_sheet_id");
    let current_category: Option<String> = row.get("replacement_badge_category");
    let current_sheet_id: Option<String> = row.get("spreadsheet_id");
    let current_gid: Option<i64> = row.get("sheet_gid");
    let current_mapping: Option<serde_json::Value> = row.get("column_mapping");
    let changed = current_id.is_some()
        && (current_sheet_id.as_deref() != Some(spreadsheet_id)
            || current_gid != Some(config.sheet_gid)
            || current_mapping != Some(serde_json::to_value(&config.columns).map_err(internal)?)
            || current_category != config.replacement_badge_category);
    let target = sqlx::query("SELECT bs.id, bs.sheet_gid, bs.column_mapping, EXISTS(SELECT 1 FROM contests WHERE badge_sheet_id = bs.id AND id <> $2) AS used_elsewhere FROM badge_sheets bs WHERE bs.spreadsheet_id = $1")
        .bind(spreadsheet_id).bind(config.contest_id).fetch_optional(&state.pool).await.map_err(internal)?;
    let target_shared_change = target.is_some_and(|row| {
        row.get::<bool, _>("used_elsewhere")
            && (row.get::<i64, _>("sheet_gid") != config.sheet_gid
                || row.get::<serde_json::Value, _>("column_mapping")
                    != serde_json::to_value(&config.columns).expect("serializable mapping"))
    });
    Ok((changed, target_shared_change))
}

fn badge_preview(config: &BadgeConfig, rows: &[Vec<String>], categories: &[&str]) -> Preview {
    let mut preview = Preview {
        digest: digest(config, rows),
        row_count: 0,
        examples: Vec::new(),
        missing_columns: Vec::new(),
        problems: Vec::new(),
        already_imported: false,
        configuration_changed: false,
    };
    if config
        .columns
        .last_updated
        .as_deref()
        .is_none_or(str::is_empty)
        || config.columns.by_whom.as_deref().is_none_or(str::is_empty)
    {
        preview
            .problems
            .push("Last updated and By whom columns are required".into());
    }
    if config
        .replacement_badge_category
        .as_deref()
        .is_some_and(|c| !categories.contains(&c))
    {
        preview
            .problems
            .push("Unknown replacement badge category".into());
    }
    let virtual_rows = if rows.is_empty() {
        vec![Vec::new()]
    } else {
        rows.to_vec()
    };
    let fields = config.columns.columns();
    match missing_headers(&virtual_rows, &[], &fields) {
        Err(errors) => {
            preview.problems.extend(errors);
            return preview;
        }
        Ok((missing, _)) => preview.missing_columns = missing,
    }
    let header = &virtual_rows[0];
    let ids: HashMap<&str, usize> = header
        .iter()
        .enumerate()
        .map(|(i, h)| (h.as_str(), i))
        .collect();
    let mut seen = HashSet::new();
    for (offset, row) in rows.iter().enumerate().skip(1) {
        if row.iter().all(|v| v.trim().is_empty()) {
            continue;
        }
        let row_number = offset + 1;
        let value = |key: &str| {
            ids.get(key)
                .and_then(|&i| row.get(i))
                .map(String::as_str)
                .unwrap_or("")
                .trim()
        };
        let request_id = value(&config.columns.request_id);
        if Uuid::parse_str(request_id).is_err() {
            preview
                .problems
                .push(format!("Row {row_number}: Request ID must be a UUID"));
        }
        if !seen.insert(request_id.to_owned()) {
            preview.problems.push(format!(
                "Row {row_number}: duplicate Request ID {request_id}"
            ));
        }
        let category = value(&config.columns.category);
        if !categories.contains(&category) {
            preview.problems.push(format!(
                "Row {row_number}: unknown or empty Category {category:?}"
            ));
        }
        let status = value(&config.columns.status);
        if !status.is_empty() && !crate::badge_sheet_migration::TARGET_STATUSES.contains(&status) {
            preview.problems.push(format!(
                "Row {row_number}: unsupported BADGES Status {status:?}"
            ));
        }
        preview.row_count += 1;
        if preview.examples.len() < 5 {
            preview.examples.push(vec![
                request_id.to_owned(),
                category.to_owned(),
                value(&config.columns.number).to_owned(),
            ]);
        }
    }
    preview
}

async fn preview_badges(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(config): Json<BadgeConfig>,
) -> ApiResult<Preview> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(auth)?;
    let (allowed, credential) = sheet_access(&state, "badges")?;
    let id = configured_sheet_id(&config.spreadsheet_url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    let (_, rows) = sheets::read_tab(&id, allowed, config.sheet_gid, credential)
        .await
        .map_err(bad)?;
    let catalog = badge_categories(&state, &id).await?;
    let names: Vec<_> = catalog.iter().map(|(name, _)| name.as_str()).collect();
    let mut preview = badge_preview(&config, &rows, &names);
    let (changed, shared) = badge_change_state(&state, &config, &id).await?;
    preview.configuration_changed = changed;
    if shared {
        preview
            .problems
            .push("Shared BADGES mapping cannot change while another contest uses it".into());
    }
    Ok(Json(preview))
}

async fn apply_badges(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<Apply<BadgeConfig>>,
) -> ApiResult<ContestView> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(auth)?;
    let connected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM badge_sheets)")
        .fetch_one(&state.pool)
        .await
        .map_err(internal)?;
    if connected {
        return Err(conflict(
            "Badge spreadsheet is already connected; use contest links",
        ));
    }
    let (allowed, credential) = sheet_access(&state, "badges")?;
    let config = &request.config;
    let id = configured_sheet_id(&config.spreadsheet_url, allowed)?;
    let allowed = allowed.unwrap_or(&id);
    let (info, rows) = sheets::read_tab(&id, allowed, config.sheet_gid, credential)
        .await
        .map_err(bad)?;
    let catalog = badge_categories(&state, &id).await?;
    let names: Vec<_> = catalog.iter().map(|(name, _)| name.as_str()).collect();
    let preview = badge_preview(config, &rows, &names);
    if request.digest != preview.digest {
        return Err(conflict("BADGES changed after preview; preview again"));
    }
    if !preview.problems.is_empty() {
        return Err(bad(preview.problems.join("; ")));
    }
    let (changed, shared) = badge_change_state(&state, config, &id).await?;
    if shared {
        return Err(conflict(
            "Shared BADGES mapping cannot change while another contest uses it",
        ));
    }
    if changed && !request.confirm_reconfiguration {
        return Err(conflict(
            "Explicit confirmation is required to change BADGES configuration",
        ));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM contests WHERE id = $1 AND EXISTS(SELECT 1 FROM checkin_bindings WHERE contest_id = $1))")
        .bind(config.contest_id).fetch_one(&state.pool).await.map_err(internal)?;
    if !exists {
        return Err(bad("Configure CHECK-IN before BADGES"));
    }
    if !preview.missing_columns.is_empty() {
        if !request.confirm_create_columns {
            return Err(conflict(
                "Explicit confirmation is required to create missing columns",
            ));
        }
        let rows_for_headers = if rows.is_empty() {
            vec![Vec::new()]
        } else {
            rows.clone()
        };
        let (_, start) = missing_headers(&rows_for_headers, &[], &config.columns.columns())
            .map_err(|e| bad(e.join("; ")))?;
        let occupied: Vec<_> = rows
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, row)| row.iter().any(|v| !v.trim().is_empty()))
            .map(|(i, _)| i)
            .collect();
        sheets::append_headers(
            &id,
            allowed,
            &sheets::HeaderAppend {
                gid: config.sheet_gid,
                column_count: info.column_count,
                start_column: start,
                headers: &preview.missing_columns,
                checkbox_headers: &[],
                occupied_row_indices: &occupied,
            },
            credential,
        )
        .await
        .map_err(bad)?;
        let (_, after) = sheets::read_tab(&id, allowed, config.sheet_gid, credential)
            .await
            .map_err(bad)?;
        let checked = badge_preview(config, &after, &names);
        if !checked.problems.is_empty() || !checked.missing_columns.is_empty() {
            return Err(conflict(
                "Created headers could not be verified; inspect the test sheet",
            ));
        }
    }
    crate::badge_sheet_migration::ensure_queue_rules(
        &id,
        allowed,
        config.sheet_gid,
        &config.columns.category,
        &config.columns.status,
        &catalog,
        credential,
    )
    .await
    .map_err(bad)?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let old = sqlx::query("SELECT c.badge_sheet_id, c.replacement_badge_category, bs.spreadsheet_id, bs.sheet_gid, bs.column_mapping FROM contests c LEFT JOIN badge_sheets bs ON bs.id = c.badge_sheet_id WHERE c.id = $1 FOR UPDATE OF c")
        .bind(config.contest_id).fetch_one(&mut *tx).await.map_err(internal)?;
    let before = old.get::<Option<Uuid>, _>("badge_sheet_id").map(|_| {
        serde_json::json!({
            "spreadsheet_id": old.get::<Option<String>, _>("spreadsheet_id"),
            "sheet_gid": old.get::<Option<i64>, _>("sheet_gid"),
            "mapping": old.get::<Option<serde_json::Value>, _>("column_mapping"),
            "replacement_badge_category": old.get::<Option<String>, _>("replacement_badge_category")
        })
    });
    let existing = sqlx::query("SELECT id, sheet_gid, column_mapping FROM badge_sheets WHERE spreadsheet_id = $1 FOR UPDATE")
        .bind(&id).fetch_optional(&mut *tx).await.map_err(internal)?;
    let mapping = serde_json::to_value(&config.columns).map_err(internal)?;
    let badge_id = if let Some(row) = existing {
        let badge_id: Uuid = row.get("id");
        let old_gid: i64 = row.get("sheet_gid");
        let old_mapping: serde_json::Value = row.get("column_mapping");
        if old_gid != config.sheet_gid || old_mapping != mapping {
            let used_elsewhere: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM contests WHERE badge_sheet_id = $1 AND id <> $2)",
            )
            .bind(badge_id)
            .bind(config.contest_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
            if used_elsewhere {
                return Err(conflict(
                    "Shared BADGES mapping cannot change while another contest uses it",
                ));
            }
            sqlx::query("UPDATE badge_sheets SET sheet_gid = $2, spreadsheet_url = $3, column_mapping = $4, mapping_version = mapping_version + 1, last_checked_at = now() WHERE id = $1")
                .bind(badge_id).bind(config.sheet_gid).bind(&config.spreadsheet_url).bind(&mapping).execute(&mut *tx).await.map_err(internal)?;
        }
        badge_id
    } else {
        let badge_id = Uuid::new_v4();
        sqlx::query("INSERT INTO badge_sheets (id, spreadsheet_id, sheet_gid, spreadsheet_url, column_mapping, last_checked_at) VALUES ($1, $2, $3, $4, $5, now())")
            .bind(badge_id).bind(&id).bind(config.sheet_gid).bind(&config.spreadsheet_url).bind(&mapping).execute(&mut *tx).await.map_err(internal)?;
        for (order, (name, hex)) in crate::badge_sheet_migration::DEFAULT_CATEGORIES
            .iter()
            .enumerate()
        {
            sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order) VALUES ($1,$2,$3,$4,$5)")
                .bind(Uuid::new_v4()).bind(badge_id).bind(name).bind(hex).bind(order as i32)
                .execute(&mut *tx).await.map_err(internal)?;
        }
        badge_id
    };
    sqlx::query("UPDATE contests SET badge_sheet_id = $2, replacement_badge_category = $3, updated_at = now() WHERE id = $1")
        .bind(config.contest_id).bind(badge_id).bind(&config.replacement_badge_category).execute(&mut *tx).await.map_err(internal)?;
    let after = serde_json::json!({"spreadsheet_id": id, "sheet_gid": config.sheet_gid,
        "mapping": config.columns, "replacement_badge_category": config.replacement_badge_category});
    if before.as_ref() != Some(&after) {
        sqlx::query("INSERT INTO contest_config_audit (id, contest_id, actor_id, action, before_json, after_json) VALUES ($1, $2, $3, 'badge_config', $4, $5)")
            .bind(Uuid::new_v4()).bind(config.contest_id).bind(session.admin.id).bind(before).bind(after)
            .execute(&mut *tx).await.map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    let contests = list_contests(State(state), headers).await?.0;
    let contest = contests
        .into_iter()
        .find(|c| c.id == config.contest_id)
        .ok_or_else(|| internal("Contest disappeared"))?;
    Ok(Json(contest))
}

#[derive(Deserialize)]
struct BadgeLinkRequest {
    contest_id: Uuid,
    badge_sheet_id: Uuid,
    replacement_badge_category: Option<String>,
}

async fn link_badges(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(request): Json<BadgeLinkRequest>,
) -> ApiResult<ContestView> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(auth)?;
    let allowed_id = state.config.badges_test_id.as_deref();
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let current = sqlx::query(
        "SELECT badge_sheet_id, replacement_badge_category, \
         EXISTS(SELECT 1 FROM checkin_bindings WHERE contest_id = contests.id) AS checkin_bound \
         FROM contests WHERE id = $1 FOR UPDATE",
    )
    .bind(request.contest_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?
    .ok_or_else(|| bad("Contest not found"))?;
    if !current.get::<bool, _>("checkin_bound") {
        return Err(bad("Configure CHECK-IN before BADGES"));
    }
    let old_sheet: Option<Uuid> = current.get("badge_sheet_id");
    let old_category: Option<String> = current.get("replacement_badge_category");
    if old_sheet.is_some() && old_sheet != Some(request.badge_sheet_id) {
        return Err(conflict("Contest is linked to a different BADGES sheet"));
    }
    let target = sqlx::query("SELECT spreadsheet_id FROM badge_sheets WHERE id = $1 FOR UPDATE")
        .bind(request.badge_sheet_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal)?;
    if target.as_ref().is_none_or(|row| {
        !state.config.allow_unlisted_spreadsheets
            && allowed_id != Some(row.get::<String, _>("spreadsheet_id").as_str())
    }) {
        return Err(bad(
            "Connect the shared BADGES sheet before linking a contest",
        ));
    }
    if let Some(category) = &request.replacement_badge_category {
        let valid: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM badge_categories WHERE badge_sheet_id = $1 AND name = $2)",
        )
        .bind(request.badge_sheet_id)
        .bind(category)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
        if !valid {
            return Err(bad("Unknown BADGES replacement category"));
        }
    }
    if old_sheet != Some(request.badge_sheet_id)
        || old_category != request.replacement_badge_category
    {
        sqlx::query("UPDATE contests SET badge_sheet_id = $2, replacement_badge_category = $3, updated_at = now() WHERE id = $1")
            .bind(request.contest_id)
            .bind(request.badge_sheet_id)
            .bind(&request.replacement_badge_category)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
        sqlx::query("INSERT INTO contest_config_audit (id, contest_id, actor_id, action, before_json, after_json) VALUES ($1,$2,$3,'badge_link',$4,$5)")
            .bind(Uuid::new_v4()).bind(request.contest_id).bind(session.admin.id)
            .bind(serde_json::json!({"badge_sheet_id": old_sheet, "replacement_badge_category": old_category}))
            .bind(serde_json::json!({"badge_sheet_id": request.badge_sheet_id, "replacement_badge_category": request.replacement_badge_category}))
            .execute(&mut *tx).await.map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    contest_view_by_id(state, headers, request.contest_id).await
}

async fn unlink_badges(
    State(state): State<AuthState>,
    Path(contest_id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<ContestView> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(auth)?;
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let current = sqlx::query(
        "SELECT badge_sheet_id, replacement_badge_category FROM contests WHERE id = $1 FOR UPDATE",
    )
    .bind(contest_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?
    .ok_or_else(|| bad("Contest not found"))?;
    let old_sheet: Option<Uuid> = current.get("badge_sheet_id");
    let old_category: Option<String> = current.get("replacement_badge_category");
    if let Some(sheet_id) = old_sheet {
        sqlx::query("SELECT id FROM badge_sheets WHERE id = $1 FOR UPDATE")
            .bind(sheet_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
        sqlx::query("UPDATE contests SET badge_sheet_id = NULL, replacement_badge_category = NULL, updated_at = now() WHERE id = $1")
            .bind(contest_id).execute(&mut *tx).await.map_err(internal)?;
        sqlx::query("INSERT INTO contest_config_audit (id, contest_id, actor_id, action, before_json, after_json) VALUES ($1,$2,$3,'badge_unlink',$4,$5)")
            .bind(Uuid::new_v4()).bind(contest_id).bind(session.admin.id)
            .bind(serde_json::json!({"badge_sheet_id": old_sheet, "replacement_badge_category": old_category}))
            .bind(serde_json::json!({"badge_sheet_id": null, "replacement_badge_category": null}))
            .execute(&mut *tx).await.map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    contest_view_by_id(state, headers, contest_id).await
}

async fn contest_view_by_id(
    state: AuthState,
    headers: HeaderMap,
    id: Uuid,
) -> ApiResult<ContestView> {
    let contests = list_contests(State(state), headers).await?.0;
    contests
        .into_iter()
        .find(|contest| contest.id == id)
        .map(Json)
        .ok_or_else(|| internal("Contest disappeared"))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn checkin() -> ImportConfig {
        ImportConfig {
            contest_id: Uuid::nil(),
            contest_name: "Test".into(),
            spreadsheet_url: "https://docs.google.com/spreadsheets/d/TEST_ID/edit".into(),
            sheet_gid: 0,
            source_sheet_gid: None,
            columns: ColumnMapping {
                number: "Number".into(),
                univ: "Univ".into(),
                team: "Team".into(),
                con1: "Con1".into(),
                con2: "Con2".into(),
                con3: "Con3".into(),
                organizer_comment: None,
                registration_status: "STATUS".into(),
                registration_comment: "REG_COMMENT".into(),
                last_updated: None,
                by_whom: None,
                material_columns: vec!["TRD".into()],
            },
        }
    }
    fn rows() -> Vec<Vec<String>> {
        vec![
            vec!["Number", "Univ", "Team", "Con1", "Con2", "Con3"],
            vec!["007", "Uni", "Stars", "A", "B", "C"],
        ]
        .into_iter()
        .map(|r| r.into_iter().map(str::to_owned).collect())
        .collect()
    }
    #[test]
    fn initial_copy_uses_only_mapped_source_values() {
        let source = rows();
        let mut source = source;
        source[0].extend(["STATUS".into(), "REG_COMMENT".into()]);
        source[1].extend(["REGISTRED".into(), "Old working result".into()]);
        let mut columns = checkin().columns;
        columns.last_updated = Some("Last updated".into());
        columns.by_whom = Some("By whom".into());
        let setup = CheckinSetup {
            contest_id: Uuid::new_v4(),
            contest_name: "Test".into(),
            spreadsheet_url: "https://docs.google.com/spreadsheets/d/TEST_ID/edit".into(),
            source_sheet_gid: 1,
            existing_target_gid: None,
            new_target_title: Some("check-in".into()),
            columns,
        };
        let (preview, teams) = setup_checkin_preview(&setup, &source);
        assert!(preview.problems.is_empty(), "{:?}", preview.problems);
        assert_eq!(teams.unwrap()[0].number, "007");
    }
    #[test]
    fn preview_identifies_missing_outputs_without_mutating_source() {
        let original = rows();
        let (preview, teams) = checkin_preview(&checkin(), &original);
        assert_eq!(
            preview.missing_columns,
            vec!["STATUS", "REG_COMMENT", "TRD"]
        );
        assert_eq!(teams.unwrap()[0].number, "007");
        assert_eq!(original, rows());
    }
    #[test]
    fn preview_rejects_bad_number_duplicate_mapping_and_existing_output() {
        let mut bad_rows = rows();
        bad_rows[1][0] = "7".into();
        assert!(
            checkin_preview(&checkin(), &bad_rows)
                .0
                .problems
                .iter()
                .any(|p| p.contains("three ASCII digits"))
        );
        let mut cfg = checkin();
        cfg.columns.registration_status = "Number".into();
        assert!(
            checkin_preview(&cfg, &rows())
                .0
                .problems
                .iter()
                .any(|p| p.contains("assigned more than once"))
        );
        let mut populated = rows();
        populated[0].push("STATUS".into());
        populated[1].push("REGISTRED".into());
        assert!(
            checkin_preview(&checkin(), &populated)
                .0
                .problems
                .iter()
                .any(|p| p.contains("existing registration output"))
        );
    }
    #[test]
    fn badge_preview_preserves_existing_request_rows_and_rejects_duplicate_ids() {
        let mapping = BadgeMapping {
            request_id: "Request ID".into(),
            category: "Category".into(),
            number: "Number".into(),
            name: "Name".into(),
            surname: "Surname".into(),
            univ: "Univ".into(),
            team: "Team".into(),
            status: "Status".into(),
            source: "Source".into(),
            created_by: "Created by".into(),
            contest: "Contest".into(),
            last_updated: Some("Last updated".into()),
            by_whom: Some("By whom".into()),
        };
        let cfg = BadgeConfig {
            contest_id: Uuid::nil(),
            spreadsheet_url: "test".into(),
            sheet_gid: 0,
            columns: mapping.clone(),
            replacement_badge_category: Some("Contestant".into()),
        };
        let id = Uuid::new_v4().to_string();
        let rows = vec![
            mapping
                .columns()
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>(),
            vec![
                id.clone(),
                "Contestant".into(),
                "007".into(),
                "".into(),
                "".into(),
                "".into(),
                "".into(),
                "Printed".into(),
            ],
        ];
        let preview = badge_preview(&cfg, &rows, &["Contestant"]);
        assert!(preview.problems.is_empty());
        assert_eq!(preview.row_count, 1);
        let blank = badge_preview(&cfg, &[], &["Contestant"]);
        assert!(blank.problems.is_empty());
        assert_eq!(blank.missing_columns.len(), 13);
        assert_eq!(blank.row_count, 0);
        let mut duplicate = rows.clone();
        duplicate.push(rows[1].clone());
        assert!(
            badge_preview(&cfg, &duplicate, &["Contestant"])
                .problems
                .iter()
                .any(|p| p.contains("duplicate Request ID"))
        );
    }
}
