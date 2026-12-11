use super::*;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Apply {
    columns: BTreeMap<Field, String>,
    digest: String,
}

fn internal(_: sqlx::Error) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

pub(super) async fn apply(
    State(state): State<AuthState>,
    Path(contest): Path<Uuid>,
    headers: HeaderMap,
    adapter: Option<Extension<Arc<dyn EventSheets>>>,
    Json(request): Json<Apply>,
) -> Result<Json<Value>, StatusCode> {
    let actor = admin_auth::authorize_mutation(&state, &headers)
        .await?
        .admin
        .id;
    if request.columns.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let proposal = Proposal {
        columns: request.columns,
    };
    let mut tx = state.pool.begin().await.map_err(internal)?;
    // Serialize setups and exclude CHECK-IN remapping through verification.
    sqlx::query("SELECT contest_id FROM checkin_bindings WHERE contest_id=$1 FOR UPDATE")
        .bind(contest)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    let binding = Binding::load(&mut tx, contest).await?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM event_export_bindings WHERE contest_id=$1)",
    )
    .bind(contest)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    if exists {
        return Err(StatusCode::CONFLICT);
    }
    let google = grid::GoogleSheets(binding.credential(&state)?);
    let sheets: &dyn EventSheets = adapter
        .as_ref()
        .map_or(&google as &dyn EventSheets, |ext| ext.0.as_ref());
    let id = &binding.spreadsheet_id;
    let gid = binding.sheet_gid;
    let grid = sheets
        .read(id, gid)
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let preview = plan(&binding, &grid, &proposal);
    if preview.digest != request.digest || !preview.problems.is_empty() {
        return Err(StatusCode::CONFLICT);
    }
    let mut requests = Vec::new();
    let width = preview
        .columns
        .iter()
        .map(|c| c.index + 1)
        .max()
        .unwrap_or(0);
    if width > grid.column_count {
        requests.push(json!({"appendDimension":{"sheetId":gid,"dimension":"COLUMNS","length":width-grid.column_count}}));
    }
    for column in preview.columns.iter().filter(|c| c.create) {
        requests.push(grid::update(
            gid,
            0,
            column.index,
            &json!({"stringValue":column.header}),
        ));
    }
    if !requests.is_empty() {
        sheets
            .write(id, requests)
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let verified = sheets
            .read(id, gid)
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let after = plan(&binding, &verified, &proposal);
        if !after.problems.is_empty()
            || after
                .columns
                .iter()
                .zip(&preview.columns)
                .any(|(a, b)| a.create || a.index != b.index)
        {
            return Err(StatusCode::CONFLICT);
        }
    }

    // Start with every team, even those without events or a registration.
    // Acquire team locks only after network I/O. The following statement sees
    // actions committed during setup. Later actions update the new rows.
    sqlx::query("SELECT id FROM teams WHERE contest_id=$1 ORDER BY id FOR UPDATE")
        .bind(contest)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    sqlx::query("INSERT INTO event_export_bindings (contest_id,spreadsheet_id,binding_digest,columns,created_by)
        VALUES ($1,$2,$3,$4,$5)")
        .bind(contest).bind(id).bind(digest(&binding)).bind(json!(proposal.columns)).bind(actor)
        .execute(&mut *tx).await.map_err(internal)?;
    sqlx::query(
        "INSERT INTO event_export_outbox (contest_id,team_id,desired_sequence)
        SELECT contest_id,team_id,last_sequence FROM team_action_state WHERE contest_id=$1",
    )
    .bind(contest)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(json!({"columns":proposal.columns})))
}
