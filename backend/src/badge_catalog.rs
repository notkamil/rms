//! Admin-managed badge category names, colors, and order.
use std::collections::HashSet;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use uuid::Uuid;

use crate::{
    admin_auth::{self, AuthState},
    admin_config::BadgeMapping,
    badge_sheet_migration,
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CategoryConfig {
    pub id: Uuid,
    pub name: String,
    pub color_hex: String,
    pub sort_order: i32,
}

#[derive(Serialize)]
struct CatalogSyncState {
    pending: bool,
    error: Option<String>,
}

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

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

pub(crate) fn router() -> Router<AuthState> {
    Router::new()
        .route(
            "/api/admin/badges/{sheet_id}/categories",
            get(list).post(replace),
        )
        .route(
            "/api/admin/badges/{sheet_id}/categories/sync",
            get(sync_state),
        )
}

pub(crate) fn validate(categories: &mut [CategoryConfig]) -> Result<(), String> {
    if categories.is_empty() || categories.len() > 50 {
        return Err("Provide 1–50 badge categories".into());
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for category in categories {
        category.name = category.name.trim().to_owned();
        category.color_hex = category.color_hex.to_ascii_uppercase();
        if !ids.insert(category.id)
            || category.name.is_empty()
            || category.name.chars().count() > 80
            || !names.insert(category.name.to_lowercase())
            || category.color_hex.len() != 7
            || !category.color_hex.starts_with('#')
            || !category.color_hex[1..]
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err("Invalid or duplicate badge category".into());
        }
    }
    Ok(())
}

async fn rows(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    sheet_id: Uuid,
) -> Result<Vec<CategoryConfig>, (StatusCode, Json<ErrorBody>)> {
    Ok(sqlx::query("SELECT id, name, color_hex, sort_order FROM badge_categories WHERE badge_sheet_id = $1 ORDER BY sort_order, name")
        .bind(sheet_id).fetch_all(&mut **tx).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Badge catalog read failed"))?
        .into_iter().map(|row| CategoryConfig {
            id: row.get("id"), name: row.get("name"),
            color_hex: row.get("color_hex"), sort_order: row.get("sort_order"),
        }).collect())
}

fn validate_append(before: &[CategoryConfig], desired: &[CategoryConfig]) -> Result<(), String> {
    if desired.len() < before.len()
        || before.iter().zip(desired).any(|(old, new)| {
            old.id != new.id
                || old.name != new.name
                || old.sort_order != new.sort_order
                || !old.color_hex.eq_ignore_ascii_case(&new.color_hex)
        })
    {
        return Err("Existing badge categories cannot be changed or removed".into());
    }
    let next_order = before
        .iter()
        .map(|category| category.sort_order)
        .max()
        .unwrap_or(-1)
        + 1;
    for (expected_order, category) in (next_order..).zip(&desired[before.len()..]) {
        if category.sort_order != expected_order {
            return Err("New badge categories must be added after existing categories".into());
        }
    }
    Ok(())
}

async fn sync_state(
    State(state): State<AuthState>,
    Path(sheet_id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<CatalogSyncState> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(|status| error(status, "Admin access required"))?;
    let row = sqlx::query("SELECT catalog_revision, catalog_applied_revision, catalog_sync_error FROM badge_sheets WHERE id = $1")
        .bind(sheet_id).fetch_optional(&state.pool).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Badge catalog sync read failed"))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Badge system was not found"))?;
    Ok(Json(CatalogSyncState {
        pending: row.get::<i64, _>("catalog_revision")
            > row.get::<i64, _>("catalog_applied_revision"),
        error: row.get("catalog_sync_error"),
    }))
}

async fn list(
    State(state): State<AuthState>,
    Path(sheet_id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<Vec<CategoryConfig>> {
    admin_auth::authenticate(&state, &headers)
        .await
        .map_err(|status| error(status, "Admin access required"))?;
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Database unavailable"))?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM badge_sheets WHERE id = $1)")
            .bind(sheet_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| {
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Badge catalog read failed",
                )
            })?;
    if !exists {
        return Err(error(StatusCode::NOT_FOUND, "Badge system was not found"));
    }
    let result = rows(&mut tx, sheet_id).await?;
    tx.commit()
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Database commit failed"))?;
    Ok(Json(result))
}

async fn replace(
    State(state): State<AuthState>,
    Path(sheet_id): Path<Uuid>,
    headers: HeaderMap,
    Json(mut desired): Json<Vec<CategoryConfig>>,
) -> ApiResult<Vec<CategoryConfig>> {
    let session = admin_auth::authorize_mutation(&state, &headers)
        .await
        .map_err(|status| error(status, "Admin access required"))?;
    validate(&mut desired).map_err(|message| error(StatusCode::BAD_REQUEST, message))?;
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Database unavailable"))?;
    let sheet = sqlx::query("SELECT spreadsheet_id FROM badge_sheets WHERE id = $1 FOR UPDATE")
        .bind(sheet_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| {
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Badge catalog lock failed",
            )
        })?;
    let sheet = sheet.ok_or_else(|| error(StatusCode::NOT_FOUND, "Badge system was not found"))?;
    let spreadsheet_id: String = sheet.get("spreadsheet_id");
    let allowed_id = state
        .config
        .badges_test_id
        .as_deref()
        .ok_or_else(|| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "BADGES test spreadsheet is not configured",
            )
        })
        .or_else(|error| {
            if state.config.allow_unlisted_spreadsheets {
                Ok(spreadsheet_id.as_str())
            } else {
                Err(error)
            }
        })?;
    if spreadsheet_id != allowed_id {
        return Err(error(
            StatusCode::CONFLICT,
            "BADGES sheet is not the authorized test sheet",
        ));
    }
    state
        .config
        .service_account_file
        .as_deref()
        .ok_or_else(|| {
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Service account is not configured",
            )
        })?;
    let before = rows(&mut tx, sheet_id).await?;
    validate_append(&before, &desired).map_err(|message| error(StatusCode::CONFLICT, message))?;
    for category in &desired[before.len()..] {
        sqlx::query("INSERT INTO badge_categories (id, badge_sheet_id, name, color_hex, sort_order) VALUES ($1,$2,$3,$4,$5)")
            .bind(category.id).bind(sheet_id).bind(&category.name).bind(&category.color_hex).bind(category.sort_order)
            .execute(&mut *tx).await
            .map_err(|_| error(StatusCode::CONFLICT, "Badge category insert failed"))?;
    }
    let after = rows(&mut tx, sheet_id).await?;
    if after != before {
        sqlx::query("INSERT INTO badge_catalog_audit (id, badge_sheet_id, actor_id, before_json, after_json) VALUES ($1,$2,$3,$4,$5)")
            .bind(Uuid::new_v4()).bind(sheet_id).bind(session.admin.id)
            .bind(serde_json::to_value(&before).expect("serializable catalog"))
            .bind(serde_json::to_value(&after).expect("serializable catalog"))
            .execute(&mut *tx).await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Badge catalog audit failed"))?;
        sqlx::query("UPDATE badge_sheets SET catalog_revision = catalog_revision + 1, catalog_sync_error = NULL WHERE id = $1")
            .bind(sheet_id).execute(&mut *tx).await
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Badge catalog sync queue failed"))?;
    }
    tx.commit()
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Database commit failed"))?;
    Ok(Json(after))
}

pub async fn sync_one(
    pool: &sqlx::PgPool,
    allowed_id: &str,
    credential: &str,
) -> Result<bool, String> {
    let row = sqlx::query("SELECT id, sheet_gid, column_mapping, catalog_revision FROM badge_sheets WHERE spreadsheet_id = $1 AND catalog_revision > catalog_applied_revision ORDER BY id LIMIT 1")
        .bind(allowed_id).fetch_optional(pool).await.map_err(|error| error.to_string())?;
    let Some(row) = row else { return Ok(false) };
    let id: Uuid = row.get("id");
    let gid: i64 = row.get("sheet_gid");
    let revision: i64 = row.get("catalog_revision");
    let mapping: BadgeMapping =
        serde_json::from_value(row.get("column_mapping")).map_err(|error| error.to_string())?;
    let categories: Vec<(String, String)> = sqlx::query_as("SELECT name, color_hex FROM badge_categories WHERE badge_sheet_id = $1 ORDER BY sort_order, name")
        .bind(id).fetch_all(pool).await.map_err(|error| error.to_string())?;
    let result = badge_sheet_migration::ensure_queue_rules(
        allowed_id,
        allowed_id,
        gid,
        &mapping.category,
        &mapping.status,
        &categories,
        credential,
    )
    .await;
    match result {
        Ok(()) => {
            sqlx::query("UPDATE badge_sheets SET catalog_applied_revision = $2, catalog_sync_error = NULL WHERE id = $1 AND catalog_revision = $2")
                .bind(id).bind(revision).execute(pool).await.map_err(|error| error.to_string())?;
            Ok(true)
        }
        Err(message) => {
            sqlx::query("UPDATE badge_sheets SET catalog_sync_error = $2 WHERE id = $1 AND catalog_revision = $3")
                .bind(id).bind(&message).bind(revision).execute(pool).await.map_err(|error| error.to_string())?;
            Err(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_rejects_duplicate_names_and_invalid_colors() {
        let mut categories = vec![CategoryConfig {
            id: Uuid::new_v4(),
            name: "Guest".into(),
            color_hex: "#ffb916".into(),
            sort_order: 0,
        }];
        validate(&mut categories).unwrap();
        assert_eq!(categories[0].color_hex, "#FFB916");
        categories.push(CategoryConfig {
            id: Uuid::new_v4(),
            name: " guest ".into(),
            color_hex: "#123456".into(),
            sort_order: 1,
        });
        assert!(validate(&mut categories).is_err());
    }

    #[test]
    fn existing_categories_are_append_only() {
        let old = CategoryConfig {
            id: Uuid::new_v4(),
            name: "Guest".into(),
            color_hex: "#FFB916".into(),
            sort_order: 0,
        };
        assert!(validate_append(std::slice::from_ref(&old), std::slice::from_ref(&old)).is_ok());
        assert!(
            validate_append(
                std::slice::from_ref(&old),
                &[
                    old.clone(),
                    CategoryConfig {
                        id: Uuid::new_v4(),
                        name: "Volunteer".into(),
                        color_hex: "#123456".into(),
                        sort_order: 1,
                    }
                ]
            )
            .is_ok()
        );
        assert!(validate_append(std::slice::from_ref(&old), &[]).is_err());
        assert!(
            validate_append(
                std::slice::from_ref(&old),
                &[
                    old.clone(),
                    CategoryConfig {
                        sort_order: -1,
                        ..old.clone()
                    }
                ]
            )
            .is_err()
        );
        assert!(
            validate_append(
                std::slice::from_ref(&old),
                &[CategoryConfig {
                    name: "OLD_Guest".into(),
                    ..old.clone()
                }]
            )
            .is_err()
        );
    }
}
