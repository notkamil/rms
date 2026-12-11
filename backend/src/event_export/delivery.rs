//! A sheet pass shares one read and one verified batch across all teams. Only
//! event export bindings are locked during I/O, so actions can continue to queue.
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sqlx::{PgPool, types::Json as DbJson};

use super::*;

type Result<T> = std::result::Result<T, String>;
pub(super) type Values = BTreeMap<Field, Value>;
pub(super) type Columns = BTreeMap<Field, String>;

// Two distinct edits can have identical values. Approval belongs to one
// observation only, even after a previous discrepancy was closed.
#[derive(Serialize, Deserialize)]
pub(super) struct Observation {
    revision: Uuid,
    pub values: Values,
}

#[derive(FromRow)]
pub(super) struct Item {
    pub team_id: Uuid,
    pub number: String,
    pub name: String,
    pub desired_sequence: i64,
    pub delivered_sequence: Option<i64>,
    pub confirmed: Option<DbJson<Values>>,
    pub attempted: Option<DbJson<Values>>,
    pub observed: Option<DbJson<Observation>>,
    admitted: bool,
    admitted_at: Option<String>,
    author: Option<String>,
    disqualified: bool,
    reason: Option<String>,
    offset_minutes: i32,
}

impl Item {
    pub fn desired(&self, columns: &Columns) -> Result<Values> {
        let mut output = Values::new();
        for &field in columns.keys() {
            let text = |s: Option<&str>| s.map_or(Value::Null, |v| json!({"stringValue":v}));
            let value = match field {
                Field::HallAdmitted => json!({"boolValue":self.admitted}),
                Field::HallAdmittedAt => {
                    let shown = self
                        .admitted_at
                        .as_deref()
                        .map(|utc| crate::display_time::format_iso(utc, self.offset_minutes))
                        .transpose()?;
                    text(shown.as_deref())
                }
                Field::HallAdmittedBy => text(self.author.as_deref()),
                Field::Disqualified => json!({"boolValue":self.disqualified}),
                Field::DisqualificationReason => text(self.reason.as_deref()),
            };
            output.insert(field, value);
        }
        Ok(output)
    }
}

pub(super) async fn items(db: &mut PgConnection, contest: Uuid) -> Result<Vec<Item>> {
    sqlx::query_as(
        r#"SELECT o.team_id, t.number, t.name, o.desired_sequence, o.delivered_sequence,
              o.confirmed, o.attempted, o.observed, a.id IS NOT NULL AS admitted,
              to_char(a.occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') AS admitted_at,
              COALESCE(i.display_name || '#' || i.public_code, 'admin:' || u.username) AS author,
              d.id IS NOT NULL AS disqualified, d.payload->>'reason' AS reason, z.offset_minutes
           FROM event_export_outbox o
           JOIN teams t ON t.id=o.team_id
           JOIN team_action_state s ON s.team_id=o.team_id
           LEFT JOIN team_events a ON a.id=s.admission_id
           LEFT JOIN team_events d ON d.id=s.disqualification_id
           LEFT JOIN registrar_installations i ON a.actor_kind='registrar' AND i.id=a.actor_id
           LEFT JOIN admin_accounts u ON a.actor_kind='admin' AND u.id=a.actor_id
           JOIN display_time_settings z ON z.id
           WHERE o.contest_id=$1 ORDER BY t.number"#)
        .bind(contest).fetch_all(db).await.map_err(|e|e.to_string())
}

pub(super) struct Layout {
    positions: BTreeMap<Field, usize>,
    rows: BTreeMap<String, Option<usize>>,
}

impl Layout {
    pub fn new(binding: &Binding, columns: &Columns, grid: &Grid) -> Result<Self> {
        let headers = grid.rows.first().ok_or("Missing headers")?;
        let number = checkin_header(&headers.values, &binding.column_mapping.number)
            .ok_or("Missing team number header")?;
        let mut positions = BTreeMap::new();
        let (input, output) = checkin_columns(&binding.column_mapping);
        let mut used = HashSet::new();
        for name in input.into_iter().chain(output) {
            if !used.insert(name) || checkin_header(&headers.values, name).is_none() {
                return Err("CHECK-IN header is missing or duplicated".into());
            }
        }
        for (&field, header) in columns {
            let index = locate(&headers.values, header)
                .ok()
                .flatten()
                .ok_or("Event header changed")?;
            if !used.insert(header) || grid.is_merged(index) {
                return Err("Event column is no longer safe".into());
            }
            positions.insert(field, index);
        }
        let mut rows = BTreeMap::new();
        for (i, row) in grid.rows.iter().enumerate().skip(1) {
            if let Some(cell) = row.values.get(number) {
                rows.entry(cell.formatted_value.trim().to_owned())
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
        }
        Ok(Self { positions, rows })
    }

    pub fn read(&self, grid: &Grid, number: &str) -> Option<Values> {
        let row = self.rows.get(number).copied().flatten()?;
        let mut values = Values::new();
        for (&field, &index) in &self.positions {
            let value = match grid.rows[row].values.get(index) {
                Some(cell) if !cell.user_entered_value.is_null() => cell.user_entered_value.clone(),
                Some(cell) if cell.occupied() => {
                    json!({"derived":cell.effective_value,"display":cell.formatted_value})
                }
                _ => Value::Null,
            };
            values.insert(field, value);
        }
        Some(values)
    }

    pub fn changes(
        &self,
        gid: i64,
        number: &str,
        current: &Values,
        desired: &Values,
    ) -> Vec<Value> {
        let row = self.rows[number].expect("read verified the team row");
        desired
            .iter()
            .filter(|(field, value)| current.get(field) != Some(value))
            .map(|(field, value)| grid::update(gid, row, self.positions[field], value))
            .collect()
    }
}

pub(super) async fn locked_binding(
    db: &mut PgConnection,
    id: &str,
) -> Result<Option<(Binding, Columns)>> {
    let Some((contest, fingerprint, DbJson(columns))) =
        sqlx::query_as::<_, (Uuid, String, DbJson<Columns>)>(
            "SELECT e.contest_id,e.binding_digest,e.columns FROM event_export_bindings e
         JOIN checkin_bindings c ON c.contest_id=e.contest_id
         WHERE e.spreadsheet_id=$1 FOR UPDATE OF e SKIP LOCKED FOR SHARE OF c",
        )
        .bind(id)
        .fetch_optional(&mut *db)
        .await
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let binding = Binding::load(db, contest)
        .await
        .map_err(|_| "Could not load CHECK-IN mapping")?;
    if binding.spreadsheet_id != id || fingerprint != digest(&binding) {
        return Err("CHECK-IN binding changed".into());
    }
    Ok(Some((binding, columns)))
}

pub(super) async fn pause(db: &mut PgConnection, item: &Item, observed: &Values) -> Result<()> {
    sqlx::query("UPDATE event_export_outbox SET observed=$2,attempted=NULL WHERE team_id=$1")
        .bind(item.team_id)
        .bind(DbJson(Observation {
            revision: Uuid::new_v4(),
            values: observed.clone(),
        }))
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) async fn confirm(db: &mut PgConnection, item: &Item, values: &Values) -> Result<()> {
    // Keep the desired sequence untouched. An action that committed during I/O
    // must remain pending after the older projection is verified.
    sqlx::query("UPDATE event_export_outbox SET delivered_sequence=$2,confirmed=$3,observed=NULL,attempted=NULL WHERE team_id=$1")
        .bind(item.team_id).bind(item.desired_sequence).bind(DbJson(values))
        .execute(db).await.map_err(|e|e.to_string())?;
    Ok(())
}

pub(super) async fn attempt(db: &mut PgConnection, item: &Item, values: &Values) -> Result<()> {
    sqlx::query("UPDATE event_export_outbox SET attempted=$2 WHERE team_id=$1")
        .bind(item.team_id)
        .bind(DbJson(values))
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) async fn read_back(
    sheets: &dyn EventSheets,
    binding: &Binding,
    columns: &Columns,
) -> Result<(Grid, Layout)> {
    let id = &binding.spreadsheet_id;
    let grid = sheets.read(id, binding.sheet_gid).await?;
    let layout = Layout::new(binding, columns, &grid)?;
    Ok((grid, layout))
}

pub async fn reconcile(pool: &PgPool, id: &str, sheets: &dyn EventSheets) -> Result<()> {
    let mut tx = pool.begin().await.map_err(|e| e.to_string())?;
    let Some((binding, columns)) = locked_binding(&mut tx, id).await? else {
        return Ok(());
    };
    let jobs = items(&mut tx, binding.contest_id).await?;
    let grid = sheets.read(id, binding.sheet_gid).await?;
    let layout = Layout::new(&binding, &columns, &grid)?;
    let mut requests = Vec::new();
    let mut updates = Vec::new();
    let mut conflicts = Vec::new();
    let mut confirmed = Vec::new();
    let mut retry = false;
    for item in &jobs {
        if item.observed.is_some() {
            continue;
        }
        let Some(current) = layout.read(&grid, &item.number) else {
            retry = true;
            continue;
        };
        let matches = item.confirmed.as_deref().map_or_else(
            || current.values().all(Value::is_null),
            |previous| previous == &current,
        );
        // Only a previous uncertain send can explain a change since confirmation.
        if !matches && item.attempted.as_deref() != Some(&current) {
            conflicts.push((item, current));
            continue;
        }
        let desired = item.desired(&columns)?;
        if desired == current {
            if !matches
                || item.attempted.is_some()
                || item.delivered_sequence != Some(item.desired_sequence)
            {
                confirmed.push((item, desired));
            }
        } else {
            requests.extend(layout.changes(binding.sheet_gid, &item.number, &current, &desired));
            updates.push((item, current, desired));
        }
    }
    if !requests.is_empty() {
        let sent = sheets.write(id, requests).await.is_ok();
        let verified = if sent {
            read_back(sheets, &binding, &columns).await.ok()
        } else {
            None
        };
        for (item, previous, desired) in updates {
            match verified
                .as_ref()
                .and_then(|(grid, layout)| layout.read(grid, &item.number))
            {
                Some(actual) if actual == desired => confirmed.push((item, desired)),
                Some(actual) if actual != previous => conflicts.push((item, actual)),
                // Trust a pending value only after Sheets acknowledged the write
                // and verification itself failed. An unsuccessful write gives no
                // authority to overwrite a later user edit matching that value.
                None if sent => {
                    attempt(&mut tx, item, &desired).await?;
                    retry = true;
                }
                _ => {
                    if item.attempted.is_some() && item.attempted.as_deref() != Some(&previous) {
                        sqlx::query(
                            "UPDATE event_export_outbox SET attempted=NULL WHERE team_id=$1",
                        )
                        .bind(item.team_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                    }
                    retry = true;
                }
            }
        }
    }
    for (item, current) in conflicts {
        pause(&mut tx, item, &current).await?
    }
    for (item, desired) in confirmed {
        confirm(&mut tx, item, &desired).await?
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    if retry {
        Err("Event export needs another delivery pass".into())
    } else {
        Ok(())
    }
}

pub async fn run_worker(pool: PgPool, allowed_id: String, credential_path: String) {
    // Reconciliation pins one DB connection to guard the binding through
    // Sheets I/O. Keep connections available for incoming actions even when
    // many managed contests become due at the same time.
    static PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let sheets = grid::GoogleSheets(&credential_path);
    let interval = Duration::from_secs(60);
    let mut last_poll = Instant::now() - interval;
    loop {
        let due = last_poll.elapsed() >= interval;
        let pending=sqlx::query_scalar::<_,bool>("SELECT EXISTS(
            SELECT 1 FROM event_export_bindings e JOIN event_export_outbox o USING (contest_id)
            WHERE e.spreadsheet_id=$1 AND o.observed IS NULL AND
            ($2 OR o.desired_sequence IS DISTINCT FROM o.delivered_sequence OR o.attempted IS NOT NULL))")
            .bind(&allowed_id).bind(due).fetch_one(&pool).await;
        let failed = match pending {
            Ok(false) => false,
            Ok(true) => {
                let _guard = PASS.lock().await;
                let result = reconcile(&pool, &allowed_id, &sheets).await;
                last_poll = Instant::now();
                result.is_err()
            }
            Err(_) => true,
        };
        if failed {
            crate::ops_logging::event("error", "event_export", "delivery_failed");
        }
        tokio::time::sleep(Duration::from_secs(if failed { 15 } else { 2 })).await;
    }
}
