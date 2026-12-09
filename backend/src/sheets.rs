use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};

use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::{Deserialize, Serialize};

use crate::import::ImportConfig;
use crate::import::SourceTeam;
use crate::sheets_pacing::{self, Kind};

#[derive(Deserialize)]
struct ServiceAccount {
    client_email: String,
    private_key: String,
    token_uri: String,
}

pub fn validate_service_account_json(value: &str) -> Result<String, &'static str> {
    let account: ServiceAccount =
        serde_json::from_str(value).map_err(|_| "Invalid service account JSON")?;
    if account.token_uri != "https://oauth2.googleapis.com/token"
        || !account.client_email.ends_with(".gserviceaccount.com")
        || account.client_email.contains(char::is_whitespace)
    {
        return Err("Invalid service account identity");
    }
    EncodingKey::from_rsa_pem(account.private_key.as_bytes())
        .map_err(|_| "Invalid service account private key")?;
    Ok(account.client_email)
}

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    iat: u64,
    exp: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Deserialize)]
struct Metadata {
    sheets: Vec<Sheet>,
}

#[derive(Deserialize)]
struct Sheet {
    properties: Properties,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Properties {
    sheet_id: i64,
    title: String,
    #[serde(default)]
    grid_properties: GridProperties,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GridProperties {
    column_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct SheetInfo {
    pub gid: i64,
    pub title: String,
    pub column_count: usize,
}

#[derive(Deserialize)]
struct Values {
    #[serde(default)]
    values: Vec<Vec<String>>,
}

pub fn spreadsheet_id(config: &ImportConfig, allowed_id: &str) -> Result<String, String> {
    if config.sheet_gid < 0 {
        return Err("sheet_gid must be nonnegative".into());
    }
    spreadsheet_id_from_url(&config.spreadsheet_url, allowed_id)
}

pub fn spreadsheet_id_from_url(spreadsheet_url: &str, allowed_id: &str) -> Result<String, String> {
    let id = spreadsheet_id_from_url_unrestricted(spreadsheet_url)?;
    if id != allowed_id {
        return Err("Spreadsheet URL is not authorized for this test run".into());
    }
    Ok(id)
}

pub fn spreadsheet_id_from_url_unrestricted(spreadsheet_url: &str) -> Result<String, String> {
    let url =
        reqwest::Url::parse(spreadsheet_url).map_err(|_| "Invalid spreadsheet URL".to_owned())?;
    if url.scheme() != "https" || url.host_str() != Some("docs.google.com") {
        return Err("Spreadsheet URL must use https://docs.google.com".into());
    }
    let parts: Vec<_> = url
        .path_segments()
        .ok_or("Invalid spreadsheet URL")?
        .collect();
    if parts.len() < 3 || parts[0] != "spreadsheets" || parts[1] != "d" || parts[2].is_empty() {
        return Err("Spreadsheet URL has no spreadsheet ID".into());
    }
    let id = parts[2];
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Spreadsheet URL has an invalid ID".into());
    }
    Ok(id.to_owned())
}

pub async fn list_tabs(
    id: &str,
    allowed_id: &str,
    credential_path: &str,
) -> Result<Vec<SheetInfo>, String> {
    if id != allowed_id {
        return Err("Spreadsheet is not the authorized test spreadsheet".into());
    }
    let (client, token) = google_token(
        credential_path,
        "https://www.googleapis.com/auth/spreadsheets.readonly",
    )
    .await?;
    metadata(&client, &token, id).await
}

async fn metadata(
    client: &reqwest::Client,
    token: &str,
    id: &str,
) -> Result<Vec<SheetInfo>, String> {
    let url = format!("https://sheets.googleapis.com/v4/spreadsheets/{id}");
    let request = client.get(url).bearer_auth(token).query(&[(
        "fields",
        "sheets(properties(sheetId,title,gridProperties(columnCount)))",
    )]);
    let response = sheets_pacing::send(request, id, Kind::Read, "Sheets metadata request").await?;
    if !response.status().is_success() {
        return Err(format!(
            "Sheets metadata request returned {}",
            response.status()
        ));
    }
    let metadata: Metadata = response
        .json()
        .await
        .map_err(|_| "Invalid Sheets metadata response")?;
    Ok(metadata
        .sheets
        .into_iter()
        .map(|sheet| SheetInfo {
            gid: sheet.properties.sheet_id,
            title: sheet.properties.title,
            column_count: sheet.properties.grid_properties.column_count,
        })
        .collect())
}

pub async fn read_tab(
    id: &str,
    allowed_id: &str,
    gid: i64,
    credential_path: &str,
) -> Result<(SheetInfo, Vec<Vec<String>>), String> {
    if id != allowed_id {
        return Err("Spreadsheet is not the authorized test spreadsheet".into());
    }
    let (client, token) = google_token(
        credential_path,
        "https://www.googleapis.com/auth/spreadsheets.readonly",
    )
    .await?;
    let info = metadata(&client, &token, id)
        .await?
        .into_iter()
        .find(|info| info.gid == gid)
        .ok_or("Selected sheet_gid was not found")?;
    if info.column_count > 702 {
        return Err(
            "Sheets with more than 702 columns are not supported by this mapping workflow".into(),
        );
    }
    let range = format!("'{}'!A:ZZ", info.title.replace('\'', "''"));
    let url = format!("https://sheets.googleapis.com/v4/spreadsheets/{id}/values/{range}");
    let request = client
        .get(url)
        .bearer_auth(token)
        .query(&[("valueRenderOption", "FORMATTED_VALUE")]);
    let response = sheets_pacing::send(request, id, Kind::Read, "Sheets values request").await?;
    if !response.status().is_success() {
        return Err(format!(
            "Sheets values request returned {}",
            response.status()
        ));
    }
    let values: Values = response
        .json()
        .await
        .map_err(|_| "Invalid Sheets values response")?;
    Ok((info, values.values))
}

pub struct HeaderAppend<'a> {
    pub gid: i64,
    pub column_count: usize,
    pub start_column: usize,
    pub headers: &'a [String],
    pub checkbox_headers: &'a [String],
    pub occupied_row_indices: &'a [usize],
}

pub async fn append_headers(
    id: &str,
    allowed_id: &str,
    request: &HeaderAppend<'_>,
    credential_path: &str,
) -> Result<(), String> {
    if id != allowed_id {
        return Err("Spreadsheet is not the authorized test spreadsheet".into());
    }
    if request.headers.is_empty() {
        return Ok(());
    }
    let (client, token) = google_token(
        credential_path,
        "https://www.googleapis.com/auth/spreadsheets",
    )
    .await?;
    let requests = header_update_requests(
        request.gid,
        request.column_count,
        request.start_column,
        request.headers,
        request.checkbox_headers,
        request.occupied_row_indices,
    );
    let url = format!("https://sheets.googleapis.com/v4/spreadsheets/{id}:batchUpdate");
    let request = client
        .post(url)
        .bearer_auth(token)
        .json(&serde_json::json!({"requests": requests}));
    let response = sheets_pacing::send(request, id, Kind::Write, "Sheets header update").await?;
    if !response.status().is_success() {
        return Err(format!(
            "Sheets header update returned {}",
            response.status()
        ));
    }
    Ok(())
}

pub struct CheckinTabSetup<'a> {
    pub source_gid: i64,
    pub existing_target_gid: Option<i64>,
    pub new_title: Option<&'a str>,
    pub config: &'a ImportConfig,
    pub teams: &'a [SourceTeam],
    pub initial_time: &'a str,
}

fn checkin_status_requests(gid: i64, column: usize) -> Vec<serde_json::Value> {
    let range = serde_json::json!({"sheetId":gid,"startRowIndex":1,
        "startColumnIndex":column,"endColumnIndex":column+1});
    let mut requests = vec![serde_json::json!({"setDataValidation":{"range":range,
        "rule":{"condition":{"type":"ONE_OF_LIST","values":[
            {"userEnteredValue":"REGISTRED"},{"userEnteredValue":"REG WITH COMM"}]},
            "strict":true,"showCustomUi":true}}})];
    for (status, rgb) in [
        ("REGISTRED", (0xd9, 0xea, 0xd3)),
        ("REG WITH COMM", (0xff, 0xf2, 0xcc)),
    ] {
        requests.push(serde_json::json!({"addConditionalFormatRule":{"rule":{
            "ranges":[range],"booleanRule":{"condition":{"type":"TEXT_EQ",
            "values":[{"userEnteredValue":status}]},"format":{"backgroundColor":{
            "red":rgb.0 as f64/255.0,"green":rgb.1 as f64/255.0,"blue":rgb.2 as f64/255.0
        }}}},"index":0}}));
    }
    requests
}

pub async fn create_checkin_tab(
    id: &str,
    allowed_id: &str,
    setup: &CheckinTabSetup<'_>,
    credential_path: &str,
) -> Result<i64, String> {
    let CheckinTabSetup {
        source_gid,
        existing_target_gid,
        new_title,
        config,
        teams,
        initial_time,
    } = setup;
    let source_gid = *source_gid;
    let existing_target_gid = *existing_target_gid;
    let new_title = *new_title;
    let config = *config;
    let teams = *teams;
    let initial_time = *initial_time;
    if id != allowed_id {
        return Err("Spreadsheet is not the authorized test spreadsheet".into());
    }
    let tabs = list_tabs(id, allowed_id, credential_path).await?;
    if !tabs.iter().any(|tab| tab.gid == source_gid) {
        return Err("Source tab no longer exists".into());
    }
    let title = match (existing_target_gid, new_title) {
        (Some(gid), None) if gid != source_gid => tabs
            .iter()
            .find(|tab| tab.gid == gid)
            .map(|tab| tab.title.clone())
            .ok_or("Target tab no longer exists")?,
        (None, Some(title))
            if !title.trim().is_empty() && !tabs.iter().any(|tab| tab.title == title) =>
        {
            title.trim().to_owned()
        }
        _ => return Err("Choose one distinct existing target tab or a new tab name".into()),
    };
    let mut headers = vec![
        &config.columns.number,
        &config.columns.univ,
        &config.columns.team,
        &config.columns.con1,
        &config.columns.con2,
        &config.columns.con3,
    ];
    if let Some(comment) = &config.columns.organizer_comment {
        headers.push(comment);
    }
    headers.extend([
        &config.columns.registration_status,
        &config.columns.registration_comment,
    ]);
    let status_column = headers.len() - 2;
    let material_start = headers.len();
    headers.extend(config.columns.material_columns.iter());
    headers.push(
        config
            .columns
            .last_updated
            .as_ref()
            .ok_or("Last updated mapping is required")?,
    );
    headers.push(
        config
            .columns
            .by_whom
            .as_ref()
            .ok_or("By whom mapping is required")?,
    );
    if headers.iter().any(|name| name.trim().is_empty())
        || headers
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len()
            != headers.len()
        || headers.len() > 702
    {
        return Err("CHECK-IN headers are empty, duplicated, or too numerous".into());
    }
    let mut gid = (uuid::Uuid::new_v4().as_u128() % 1_000_000_000) as i64 + 1;
    while tabs.iter().any(|tab| tab.gid == gid) {
        gid = (uuid::Uuid::new_v4().as_u128() % 1_000_000_000) as i64 + 1;
    }
    let mut requests = Vec::new();
    if let Some(old_gid) = existing_target_gid {
        requests.push(serde_json::json!({"deleteSheet":{"sheetId":old_gid}}));
    }
    requests.push(serde_json::json!({"addSheet":{"properties":{"sheetId":gid,"title":title,
        "gridProperties":{"rowCount":(teams.len()+1).max(1000),"columnCount":headers.len().max(26)}}}}));
    let mut rows = Vec::with_capacity(teams.len() + 1);
    rows.push(serde_json::json!({"values":headers.iter().map(|name|
        serde_json::json!({"userEnteredValue":{"stringValue":name}})).collect::<Vec<_>>() }));
    for team in teams {
        let mut values = vec![
            team.number.clone(),
            team.univ.clone(),
            team.name.clone(),
            team.slots[0].clone().unwrap_or_default(),
            team.slots[1].clone().unwrap_or_default(),
            team.slots[2].clone().unwrap_or_default(),
        ];
        if config.columns.organizer_comment.is_some() {
            values.push(team.organizer_comment.clone());
        }
        values.extend([String::new(), String::new()]);
        let mut cells: Vec<serde_json::Value> = values
            .into_iter()
            .map(|value| serde_json::json!({"userEnteredValue":{"stringValue":value}}))
            .collect();
        for _ in &config.columns.material_columns {
            cells.push(serde_json::json!({"userEnteredValue":{"boolValue":false}}));
        }
        cells.push(serde_json::json!({"userEnteredValue":{"stringValue":initial_time}}));
        cells.push(serde_json::json!({"userEnteredValue":{"stringValue":"initial"}}));
        rows.push(serde_json::json!({"values":cells}));
    }
    requests.push(
        serde_json::json!({"updateCells":{"start":{"sheetId":gid,"rowIndex":0,"columnIndex":0},
        "rows":rows,"fields":"userEnteredValue"}}),
    );
    requests.extend(checkin_status_requests(gid, status_column));
    if !teams.is_empty() {
        let range = |column: usize| {
            serde_json::json!({"sheetId":gid,"startRowIndex":1,
            "endRowIndex":teams.len()+1,"startColumnIndex":column,"endColumnIndex":column+1})
        };
        requests.push(serde_json::json!({"repeatCell":{"range":range(0),
            "cell":{"userEnteredFormat":{"numberFormat":{"type":"TEXT"}}},
            "fields":"userEnteredFormat.numberFormat"}}));
        for column in material_start..material_start + config.columns.material_columns.len() {
            requests.push(
                serde_json::json!({"setDataValidation":{"range":range(column),
                "rule":{"condition":{"type":"BOOLEAN"},"strict":true}}}),
            );
        }
    }
    let (client, token) = google_token(
        credential_path,
        "https://www.googleapis.com/auth/spreadsheets",
    )
    .await?;
    let request = client
        .post(format!(
            "https://sheets.googleapis.com/v4/spreadsheets/{id}:batchUpdate"
        ))
        .bearer_auth(token)
        .json(&serde_json::json!({"requests":requests}));
    let response = sheets_pacing::send(request, id, Kind::Write, "CHECK-IN tab creation").await?;
    if !response.status().is_success() {
        return Err(format!(
            "CHECK-IN tab creation returned {}",
            response.status()
        ));
    }
    Ok(gid)
}

fn header_update_requests(
    gid: i64,
    column_count: usize,
    start_column: usize,
    headers: &[String],
    checkbox_headers: &[String],
    occupied_row_indices: &[usize],
) -> Vec<serde_json::Value> {
    let mut requests = Vec::new();
    if start_column + headers.len() > column_count {
        requests.push(serde_json::json!({"appendDimension": {"sheetId": gid, "dimension": "COLUMNS", "length": start_column + headers.len() - column_count}}));
    }
    let cells: Vec<_> = headers
        .iter()
        .map(|header| serde_json::json!({"userEnteredValue": {"stringValue": header}}))
        .collect();
    requests.push(serde_json::json!({"updateCells": {"start": {"sheetId": gid, "rowIndex": 0, "columnIndex": start_column},
        "rows": [{"values": cells}], "fields": "userEnteredValue"}}));
    let mut indices = occupied_row_indices.to_vec();
    indices.sort_unstable();
    indices.dedup();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for row in indices {
        if let Some(last) = runs.last_mut()
            && last.1 == row
        {
            last.1 = row + 1;
        } else {
            runs.push((row, row + 1));
        }
    }
    for (offset, header) in headers.iter().enumerate() {
        if !checkbox_headers.contains(header) {
            continue;
        }
        let column = start_column + offset;
        for (start, end) in &runs {
            let range = serde_json::json!({"sheetId": gid, "startRowIndex": start, "endRowIndex": end,
                "startColumnIndex": column, "endColumnIndex": column + 1});
            requests.push(serde_json::json!({"setDataValidation": {"range": range,
                "rule": {"condition": {"type": "BOOLEAN"}, "strict": true}}}));
            requests.push(serde_json::json!({"repeatCell": {"range": range, "cell": {}, "fields": "userEnteredValue"}}));
        }
    }
    requests
}

pub async fn read_checkin(
    config: &ImportConfig,
    allowed_id: &str,
    credential_path: &str,
) -> Result<Vec<Vec<String>>, String> {
    Ok(read_checkin_tab(config, allowed_id, credential_path)
        .await?
        .1)
}

pub async fn read_checkin_tab(
    config: &ImportConfig,
    allowed_id: &str,
    credential_path: &str,
) -> Result<(String, Vec<Vec<String>>), String> {
    let id = spreadsheet_id(config, allowed_id)?;
    let (info, rows) = read_tab(&id, allowed_id, config.sheet_gid, credential_path).await?;
    Ok((info.title, rows))
}

pub(crate) async fn google_token(
    credential_path: &str,
    scope: &str,
) -> Result<(reqwest::Client, String), String> {
    let credential_text = fs::read_to_string(credential_path)
        .map_err(|e| format!("Cannot read service account file: {e}"))?;
    let account: ServiceAccount = serde_json::from_str(&credential_text)
        .map_err(|_| "Invalid service account JSON".to_owned())?;
    if account.token_uri != "https://oauth2.googleapis.com/token" {
        return Err("Unexpected service account token URI".into());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "System clock is invalid")?
        .as_secs();
    let claims = Claims {
        iss: &account.client_email,
        scope,
        aud: &account.token_uri,
        iat: now,
        exp: now + 3600,
    };
    let assertion = encode(
        &Header::new(Algorithm::RS256),
        &claims,
        &EncodingKey::from_rsa_pem(account.private_key.as_bytes())
            .map_err(|_| "Invalid service account private key")?,
    )
    .map_err(|_| "Cannot sign service account assertion")?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let token_response = client
        .post(&account.token_uri)
        .form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", &assertion),
        ])
        .send()
        .await
        .map_err(|e| format!("Google token request failed: {e}"))?;
    if !token_response.status().is_success() {
        return Err(format!(
            "Google token request returned {}",
            token_response.status()
        ));
    }
    let token: TokenResponse = token_response
        .json()
        .await
        .map_err(|_| "Invalid Google token response")?;
    Ok((client, token.access_token))
}

#[derive(Serialize)]
struct ValueRange<'a> {
    range: &'a str,
    values: Vec<Vec<serde_json::Value>>,
}

pub async fn write_cells(
    spreadsheet_id: &str,
    allowed_id: &str,
    cells: &[(String, serde_json::Value)],
    credential_path: &str,
) -> Result<(), String> {
    if spreadsheet_id != allowed_id {
        return Err("Sheets write target is not the authorized test spreadsheet".into());
    }
    let (client, token) = google_token(
        credential_path,
        "https://www.googleapis.com/auth/spreadsheets",
    )
    .await?;
    let data: Vec<ValueRange<'_>> = cells
        .iter()
        .map(|(range, value)| ValueRange {
            range,
            values: vec![vec![value.clone()]],
        })
        .collect();
    let url = format!(
        "https://sheets.googleapis.com/v4/spreadsheets/{spreadsheet_id}/values:batchUpdate"
    );
    let request = client
        .post(url)
        .bearer_auth(token)
        .json(&serde_json::json!({"valueInputOption": "RAW", "data": data}));
    let response =
        sheets_pacing::send(request, spreadsheet_id, Kind::Write, "Sheets write").await?;
    if !response.status().is_success() {
        return Err(format!("Sheets write returned {}", response.status()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn only_explicit_test_spreadsheet_is_accepted() {
        let config = ImportConfig { contest_id: Uuid::nil(), contest_name: "Test".into(), spreadsheet_url: "https://docs.google.com/spreadsheets/d/TEST_ID/edit?gid=0".into(), sheet_gid: 0, source_sheet_gid: None, columns: serde_json::from_str(r#"{"number":"Number","univ":"Univ","team":"Team","con1":"Con1","con2":"Con2","con3":"Con3","registration_status":"STATUS","registration_comment":"REG_COMMENT"}"#).unwrap() };
        assert_eq!(spreadsheet_id(&config, "TEST_ID").unwrap(), "TEST_ID");
        assert!(spreadsheet_id(&config, "OTHER_ID").is_err());
    }

    #[test]
    fn managed_spreadsheet_url_accepts_multiple_google_files_but_rejects_other_hosts() {
        assert_eq!(
            spreadsheet_id_from_url_unrestricted(
                "https://docs.google.com/spreadsheets/d/FIRST_ID/edit?gid=0"
            )
            .unwrap(),
            "FIRST_ID"
        );
        assert_eq!(
            spreadsheet_id_from_url_unrestricted(
                "https://docs.google.com/spreadsheets/d/SECOND_ID/edit"
            )
            .unwrap(),
            "SECOND_ID"
        );
        assert!(
            spreadsheet_id_from_url_unrestricted(
                "https://docs.google.com.evil.example/spreadsheets/d/FIRST_ID/edit"
            )
            .is_err()
        );
        assert!(
            spreadsheet_id_from_url_unrestricted(
                "http://docs.google.com/spreadsheets/d/FIRST_ID/edit"
            )
            .is_err()
        );
        assert!(validate_service_account_json(r#"{"client_email":"fake@example.com","private_key":"not a key","token_uri":"https://oauth2.googleapis.com/token"}"#).is_err());
    }

    #[test]
    fn header_batch_only_targets_new_columns_and_occupied_checkbox_rows() {
        let requests = header_update_requests(
            0,
            2,
            3,
            &["Printed".into(), "Note".into()],
            &["Printed".into()],
            &[1, 2, 4],
        );
        assert_eq!(requests[0]["appendDimension"]["length"], 3);
        assert_eq!(requests[1]["updateCells"]["start"]["columnIndex"], 3);
        assert_eq!(
            requests[2]["setDataValidation"]["range"]["startRowIndex"],
            1
        );
        assert_eq!(requests[2]["setDataValidation"]["range"]["endRowIndex"], 3);
        assert_eq!(requests[3]["repeatCell"]["fields"], "userEnteredValue");
        assert_eq!(
            requests[4]["setDataValidation"]["range"]["startRowIndex"],
            4
        );
        assert_eq!(requests.len(), 6);
    }

    #[test]
    fn new_checkin_status_rule_covers_every_data_row_and_only_two_values() {
        let requests = checkin_status_requests(42, 7);
        let rule = &requests[0]["setDataValidation"];
        assert_eq!(rule["range"]["sheetId"], 42);
        assert_eq!(rule["range"]["startRowIndex"], 1);
        assert!(rule["range"].get("endRowIndex").is_none());
        assert_eq!(rule["rule"]["condition"]["type"], "ONE_OF_LIST");
        assert_eq!(
            rule["rule"]["condition"]["values"],
            serde_json::json!([
                {"userEnteredValue":"REGISTRED"},{"userEnteredValue":"REG WITH COMM"}
            ])
        );
        assert_eq!(rule["rule"]["strict"], true);
        assert_eq!(requests.len(), 3);
        assert_eq!(
            requests[1]["addConditionalFormatRule"]["rule"]["booleanRule"]["condition"]["values"]
                [0]["userEnteredValue"],
            "REGISTRED"
        );
        assert_eq!(
            requests[2]["addConditionalFormatRule"]["rule"]["booleanRule"]["condition"]["values"]
                [0]["userEnteredValue"],
            "REG WITH COMM"
        );
    }
}
