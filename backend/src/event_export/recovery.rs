//! An administrator approves a particular observation. The export remains paused
//! until the corresponding team has been re-read and its current values verified.
use serde_json::{Value, json};
use sqlx::types::Json as DbJson;

use super::{
    delivery::{self, Columns, Item},
    *,
};

fn internal(_: impl std::fmt::Display) -> StatusCode {
    StatusCode::INTERNAL_SERVER_ERROR
}

fn observation_digest(item: &Item) -> String {
    digest(&(item.team_id, &item.confirmed, &item.observed))
}

pub(super) async fn status(
    State(state): State<AuthState>,
    Path(contest): Path<Uuid>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, StatusCode> {
    admin_auth::authenticate(&state, &headers).await?;
    let mut db = state.pool.acquire().await.map_err(internal)?;
    let (columns, fingerprint): (Option<DbJson<Columns>>, Option<String>) = sqlx::query_as(
        "SELECT e.columns,e.binding_digest FROM contests c
         LEFT JOIN event_export_bindings e ON e.contest_id=c.id WHERE c.id=$1",
    )
    .bind(contest)
    .fetch_optional(&mut *db)
    .await
    .map_err(internal)?
    .ok_or(StatusCode::NOT_FOUND)?;
    let mut pending = 0;
    let mut paused = Vec::new();
    let mut blocked = false;
    if let Some(ref fields) = columns {
        let binding = Binding::load(&mut db, contest).await?;
        blocked = Some(digest(&binding)) != fingerprint || binding.credential(&state).is_err();
        for item in delivery::items(&mut db, contest).await.map_err(internal)? {
            if let Some(observed) = &item.observed {
                paused.push(json!({
                    "team_id":item.team_id,"number":item.number,"name":item.name,
                    "digest":observation_digest(&item),
                    "confirmed":item.confirmed,"observed":observed.values,
                    "desired":item.desired(fields).map_err(internal)?,
                }));
            } else if item.delivered_sequence != Some(item.desired_sequence)
                || item.attempted.is_some()
            {
                pending += 1;
            }
        }
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({"columns":columns,"pending":pending,"paused":paused,"blocked":blocked})),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Restore {
    confirmed: bool,
    digest: String,
}

pub(super) async fn restore(
    State(state): State<AuthState>,
    Path((contest, team)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    adapter: Option<Extension<Arc<dyn EventSheets>>>,
    Json(request): Json<Restore>,
) -> Result<Json<Value>, StatusCode> {
    admin_auth::authorize_mutation(&state, &headers).await?;
    if !request.confirmed {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut tx = state.pool.begin().await.map_err(internal)?;
    let id: String =
        sqlx::query_scalar("SELECT spreadsheet_id FROM event_export_bindings WHERE contest_id=$1")
            .bind(contest)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal)?
            .ok_or(StatusCode::NOT_FOUND)?;
    let (binding, columns) = delivery::locked_binding(&mut tx, &id)
        .await
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?
        .ok_or(StatusCode::LOCKED)?;
    let item = delivery::items(&mut tx, contest)
        .await
        .map_err(internal)?
        .into_iter()
        .find(|i| i.team_id == team)
        .ok_or(StatusCode::NOT_FOUND)?;
    let observed = item.observed.as_deref().ok_or(StatusCode::CONFLICT)?;
    if observation_digest(&item) != request.digest {
        return Err(StatusCode::CONFLICT);
    }
    let google = grid::GoogleSheets(binding.credential(&state)?);
    let sheets: &dyn EventSheets = adapter
        .as_ref()
        .map_or(&google as &dyn EventSheets, |ext| ext.0.as_ref());
    let grid = sheets
        .read(&id, binding.sheet_gid)
        .await
        .map_err(|_| StatusCode::BAD_GATEWAY)?;
    let layout = delivery::Layout::new(&binding, &columns, &grid)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let current = layout
        .read(&grid, &item.number)
        .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    if current != observed.values {
        delivery::pause(&mut tx, &item, &current)
            .await
            .map_err(internal)?;
        tx.commit().await.map_err(internal)?;
        return Err(StatusCode::CONFLICT);
    }
    let desired = item.desired(&columns).map_err(internal)?;
    if current != desired {
        let requests = layout.changes(binding.sheet_gid, &item.number, &current, &desired);
        sheets
            .write(&id, requests)
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let (verified, layout) = delivery::read_back(sheets, &binding, &columns)
            .await
            .map_err(|_| StatusCode::BAD_GATEWAY)?;
        let actual = layout
            .read(&verified, &item.number)
            .ok_or(StatusCode::BAD_GATEWAY)?;
        if actual != desired {
            if actual == current {
                return Err(StatusCode::BAD_GATEWAY);
            }
            delivery::pause(&mut tx, &item, &actual)
                .await
                .map_err(internal)?;
            tx.commit().await.map_err(internal)?;
            return Err(StatusCode::CONFLICT);
        }
    }
    delivery::confirm(&mut tx, &item, &desired)
        .await
        .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    Ok(Json(json!({"restored":true})))
}
