//! Read formatted team numbers and underlying cell values in a single snapshot.
//! FORMATTED_VALUE alone hides formulas, zeroes and custom-formatted data.
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{sheets, sheets_pacing};

pub trait EventSheets: Send + Sync {
    fn write<'a>(&'a self, id: &'a str, requests: Vec<Value>) -> BoxFuture<'a, Result<(), String>>;
    fn read<'a>(&'a self, id: &'a str, gid: i64) -> BoxFuture<'a, Result<Grid, String>>;
}

pub(super) struct GoogleSheets<'a>(pub &'a str);

impl EventSheets for GoogleSheets<'_> {
    fn write<'a>(&'a self, id: &'a str, requests: Vec<Value>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let (client, token) =
                sheets::google_token(self.0, "https://www.googleapis.com/auth/spreadsheets")
                    .await?;
            let url = format!("https://sheets.googleapis.com/v4/spreadsheets/{id}:batchUpdate");
            let request = client
                .post(url)
                .bearer_auth(token)
                .json(&json!({"requests":requests}));
            let response = sheets_pacing::send(
                request,
                id,
                sheets_pacing::Kind::Write,
                "Event export write",
            )
            .await?;
            if !response.status().is_success() {
                return Err(format!("Sheets update returned {}", response.status()));
            }
            Ok(())
        })
    }

    fn read<'a>(&'a self, id: &'a str, gid: i64) -> BoxFuture<'a, Result<Grid, String>> {
        Box::pin(async move {
            let (client, token) = sheets::google_token(
                self.0,
                "https://www.googleapis.com/auth/spreadsheets.readonly",
            )
            .await?;
            // Target the immutable tab ID, never the initial import tab or a title.
            let url = format!("https://sheets.googleapis.com/v4/spreadsheets/{id}:getByDataFilter");
            let request = client.post(url).bearer_auth(token)
                .query(&[("fields", "sheets(properties(sheetId,title,gridProperties(columnCount)),merges,data(startRow,startColumn,rowData(values(userEnteredValue,effectiveValue,formattedValue))))")])
                .json(&json!({"dataFilters":[{"gridRange":{"sheetId":gid}}],"includeGridData":true}));
            let response = sheets_pacing::send(
                request,
                id,
                sheets_pacing::Kind::Read,
                "Event export preview",
            )
            .await?;
            if !response.status().is_success() {
                return Err(format!("Sheets read returned {}", response.status()));
            }
            Grid::from_response(
                response
                    .json()
                    .await
                    .map_err(|_| "Invalid Sheets response")?,
                gid,
            )
        })
    }
}

#[derive(Serialize)]
pub struct Grid {
    pub(super) title: String,
    pub(super) column_count: usize,
    pub(super) rows: Vec<Row>,
    merges: Vec<Merge>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Merge {
    #[serde(default)]
    start_column_index: usize,
    end_column_index: usize,
    #[serde(default)]
    start_row_index: usize,
    end_row_index: usize,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    #[serde(default)]
    pub values: Vec<Cell>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Cell {
    pub user_entered_value: Value,
    pub effective_value: Value,
    pub formatted_value: String,
}

impl Cell {
    pub fn occupied(&self) -> bool {
        !self.user_entered_value.is_null()
            || !self.effective_value.is_null()
            || !self.formatted_value.is_empty()
    }

    pub fn literal(&self) -> Option<&str> {
        self.user_entered_value.get("stringValue")?.as_str()
    }
}

impl Grid {
    pub(super) fn is_merged(&self, column: usize) -> bool {
        self.merges
            .iter()
            .any(|range| (range.start_column_index..range.end_column_index).contains(&column))
    }

    pub fn from_response(mut response: Value, gid: i64) -> Result<Self, String> {
        let Some([sheet]) = response["sheets"].as_array_mut().map(Vec::as_mut_slice) else {
            return Err("Missing or ambiguous CHECK-IN sheet".into());
        };
        let props = &sheet["properties"];
        if props["sheetId"].as_i64() != Some(gid) {
            return Err("CHECK-IN sheet changed".into());
        }
        let title = props["title"]
            .as_str()
            .ok_or("Missing sheet title")?
            .to_owned();
        let column_count = props["gridProperties"]["columnCount"]
            .as_u64()
            .ok_or("Missing grid width")? as usize;
        let merges = match sheet.get_mut("merges") {
            Some(ranges) => {
                serde_json::from_value(ranges.take()).map_err(|_| "Invalid merged ranges")?
            }
            None => Vec::new(),
        };
        let Some([grid]) = sheet["data"].as_array_mut().map(Vec::as_mut_slice) else {
            return Err("Incomplete CHECK-IN grid".into());
        };
        if ["startRow", "startColumn"]
            .iter()
            .any(|key| grid[*key].as_u64().unwrap_or(0) != 0)
        {
            return Err("Unexpected CHECK-IN grid origin".into());
        }
        // An empty tab has no rowData. The planner will flag its missing headers.
        let rows = match grid.get_mut("rowData") {
            Some(rows) => {
                serde_json::from_value(rows.take()).map_err(|_| "Invalid CHECK-IN rows")?
            }
            None => Vec::new(),
        };
        Ok(Self {
            title,
            column_count,
            rows,
            merges,
        })
    }
}

// Update a single typed value. A missing value with this field mask clears the
// cell without affecting formatting, validation, notes or adjacent columns.
pub(super) fn update(gid: i64, row: usize, column: usize, value: &Value) -> Value {
    let cell = if value.is_null() {
        json!({})
    } else {
        json!({"userEnteredValue":value})
    };
    json!({"updateCells":{"start":{"sheetId":gid,"rowIndex":row,"columnIndex":column},
        "rows":[{"values":[cell]}],"fields":"userEnteredValue"}})
}
