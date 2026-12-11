//! Optional event columns on the contest's CHECK-IN tab.
mod delivery;
mod grid;
pub use delivery::{reconcile, run_worker};
mod recovery;
mod setup;

use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{FromRow, PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    admin_config::{checkin_columns, configured_sheet_id, sheet_access},
    import::ColumnMapping,
};

pub use grid::{EventSheets, Grid};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Field {
    HallAdmitted,
    HallAdmittedAt,
    HallAdmittedBy,
    Disqualified,
    DisqualificationReason,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proposal {
    columns: BTreeMap<Field, String>,
}

#[derive(FromRow, Serialize)]
struct Binding {
    contest_id: Uuid,
    spreadsheet_id: String,
    spreadsheet_url: String,
    sheet_gid: i64,
    source_sheet_gid: Option<i64>,
    header_row: i32,
    mapping_version: i32,
    #[sqlx(json)]
    column_mapping: ColumnMapping,
    teams: Vec<String>,
}

impl Binding {
    async fn load(pool: &mut PgConnection, contest: Uuid) -> Result<Self, StatusCode> {
        sqlx::query_as("SELECT b.contest_id, b.spreadsheet_id, b.spreadsheet_url, b.sheet_gid,
            b.source_sheet_gid, b.header_row, b.mapping_version, b.column_mapping,
            ARRAY(SELECT number::text FROM teams WHERE contest_id = b.contest_id ORDER BY number) AS teams
            FROM checkin_bindings b WHERE b.contest_id = $1")
            .bind(contest).fetch_optional(pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .ok_or(StatusCode::NOT_FOUND)
    }

    fn credential<'a>(&self, state: &'a AuthState) -> Result<&'a str, StatusCode> {
        let (allowed, path) = sheet_access(state, "checkin").map_err(|e| e.0)?;
        let id = configured_sheet_id(&self.spreadsheet_url, allowed).map_err(|e| e.0)?;
        if id != self.spreadsheet_id
            || Some(self.sheet_gid) == self.source_sheet_gid
            || self.header_row != 1
        {
            return Err(StatusCode::CONFLICT);
        }
        Ok(path)
    }
}

#[derive(Serialize)]
struct Sheet<'a> {
    spreadsheet_id: &'a str,
    gid: i64,
    title: &'a str,
}

#[derive(Serialize)]
struct Column<'a> {
    #[serde(skip)]
    index: usize,
    field: Field,
    header: &'a str,
    column: String,
    create: bool,
}

#[derive(Serialize)]
struct Problem {
    code: &'static str,
    target: String,
}

#[derive(Serialize)]
struct Preview<'a> {
    sheet: Sheet<'a>,
    checkin: &'a ColumnMapping,
    team_count: usize,
    columns: Vec<Column<'a>>,
    problems: Vec<Problem>,
    digest: String,
}

fn column_label(mut index: usize) -> String {
    let mut label = String::new();
    loop {
        label.insert(0, (b'A' + (index % 26) as u8) as char);
        if index < 26 {
            return label;
        }
        index = index / 26 - 1;
    }
}

// Existing CHECK-IN mappings use the displayed header verbatim, including
// whitespace and formula results. Keep that contract for the team identifier too.
fn checkin_header(headers: &[grid::Cell], name: &str) -> Option<usize> {
    let mut matches = headers
        .iter()
        .enumerate()
        .filter(|(_, cell)| cell.formatted_value == name);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

// A missing proposed header may be appended. A formula, near match or duplicate
// is ambiguous and must never be treated as permission to take over a column.
fn locate(headers: &[grid::Cell], name: &str) -> Result<Option<usize>, ()> {
    if name.trim().is_empty() || name != name.trim() || name.chars().any(char::is_control) {
        return Err(());
    }
    let mut found = None;
    for (index, cell) in headers.iter().enumerate() {
        if cell.formatted_value.trim() == name || cell.literal().is_some_and(|v| v.trim() == name) {
            if cell.literal() != Some(name) || cell.formatted_value != name || found.is_some() {
                return Err(());
            }
            found = Some(index);
        }
    }
    Ok(found)
}

fn plan<'a>(binding: &'a Binding, grid: &'a Grid, proposal: &'a Proposal) -> Preview<'a> {
    let mut problems = Vec::new();
    let mut report = |code, target: &str| {
        problems.push(Problem {
            code,
            target: target.into(),
        })
    };
    let headers = grid.rows.first().map_or(&[][..], |row| &row.values);
    let (sources, outputs) = checkin_columns(&binding.column_mapping);
    let mut used = HashSet::new();
    for name in sources.into_iter().chain(outputs) {
        if !used.insert(name) {
            report("overlap", name);
        } else if checkin_header(headers, name).is_none() {
            report("invalid_header", name);
        }
    }

    if let Some(index) = checkin_header(headers, &binding.column_mapping.number) {
        let mut numbers = BTreeMap::new();
        for row in grid.rows.iter().skip(1) {
            if let Some(cell) = row.values.get(index) {
                *numbers.entry(cell.formatted_value.trim()).or_insert(0) += 1;
            }
        }
        for number in &binding.teams {
            if numbers.get(number.as_str()) != Some(&1) {
                report("invalid_team", number);
            }
        }
    }

    // Ignore trailing formatting, but never append on top of data below a blank header.
    let mut next = grid
        .rows
        .iter()
        .filter_map(|row| row.values.iter().rposition(grid::Cell::occupied))
        .max()
        .map_or(0, |n| n + 1);
    let mut columns = Vec::new();
    for (&field, name) in &proposal.columns {
        if !used.insert(name) {
            report("overlap", name);
            continue;
        }
        let index = match locate(headers, name) {
            Err(()) => {
                report("invalid_header", name);
                continue;
            }
            Ok(index) => index,
        };
        let destination = index.unwrap_or(next);
        let column = column_label(destination);
        if grid.is_merged(destination) {
            report("merged", &column);
        }
        if let Some(index) = index {
            for (row_no, row) in grid.rows.iter().enumerate().skip(1) {
                if row.values.get(index).is_some_and(grid::Cell::occupied) {
                    report("occupied", &format!("{column}{}", row_no + 1));
                }
            }
        } else {
            next += 1;
        }
        columns.push(Column {
            index: destination,
            field,
            header: name,
            column,
            create: index.is_none(),
        });
    }
    if next > 702 || grid.column_count > 702 {
        report("too_wide", "ZZ");
    }

    Preview {
        sheet: Sheet {
            spreadsheet_id: &binding.spreadsheet_id,
            gid: binding.sheet_gid,
            title: &grid.title,
        },
        checkin: &binding.column_mapping,
        team_count: binding.teams.len(),
        columns,
        problems,
        digest: digest(&(binding, grid, proposal)),
    }
}

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route(
            "/api/admin/contests/{id}/event-export",
            get(recovery::status),
        )
        .route(
            "/api/admin/contests/{id}/event-export/{team}/restore",
            post(recovery::restore),
        )
        .route(
            "/api/admin/contests/{id}/event-export/apply",
            post(setup::apply),
        )
        .route(
            "/api/admin/contests/{id}/event-export/preview",
            post(preview),
        )
}

async fn preview(
    State(state): State<AuthState>,
    Path(contest): Path<Uuid>,
    headers: HeaderMap,
    adapter: Option<Extension<Arc<dyn EventSheets>>>,
    Json(proposal): Json<Proposal>,
) -> Result<impl IntoResponse, StatusCode> {
    admin_auth::authorize_mutation(&state, &headers).await?;
    if proposal.columns.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let binding = Binding::load(
        &mut *state
            .pool
            .acquire()
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        contest,
    )
    .await?;
    let google = grid::GoogleSheets(binding.credential(&state)?);
    let sheets: &dyn EventSheets = adapter
        .as_ref()
        .map_or(&google as &dyn EventSheets, |ext| ext.0.as_ref());
    let grid = sheets
        .read(&binding.spreadsheet_id, binding.sheet_gid)
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(plan(&binding, &grid, &proposal)),
    )
        .into_response())
}

fn digest(value: &impl Serialize) -> String {
    let bytes = serde_json::to_vec(value).expect("serializable export data");
    format!("{:x}", Sha256::digest(bytes))
}

pub async fn enqueue(
    tx: &mut Transaction<'_, Postgres>,
    contest: Uuid,
    team: Uuid,
    sequence: i64,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE event_export_outbox SET desired_sequence=$3 WHERE contest_id=$1 AND team_id=$2",
    )
    .bind(contest)
    .bind(team)
    .bind(sequence)
    .execute(&mut **tx)
    .await
    .map_err(|e| e.to_string())?;
    Ok(())
}
