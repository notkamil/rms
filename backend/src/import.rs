use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ImportConfig {
    pub contest_id: Uuid,
    pub contest_name: String,
    pub spreadsheet_url: String,
    pub sheet_gid: i64,
    #[serde(default)]
    pub source_sheet_gid: Option<i64>,
    pub columns: ColumnMapping,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ColumnMapping {
    pub number: String,
    pub univ: String,
    pub team: String,
    pub con1: String,
    pub con2: String,
    pub con3: String,
    pub organizer_comment: Option<String>,
    pub registration_status: String,
    pub registration_comment: String,
    #[serde(default)]
    pub last_updated: Option<String>,
    #[serde(default)]
    pub by_whom: Option<String>,
    #[serde(default)]
    pub material_columns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceTeam {
    pub row: usize,
    pub number: String,
    pub univ: String,
    pub name: String,
    pub organizer_comment: String,
    pub slots: [Option<String>; 3],
    pub source_hash: String,
}

fn cell(row: &[String], index: usize) -> &str {
    row.get(index).map(String::as_str).unwrap_or("")
}

fn optional_slot(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.to_owned())
    }
}

pub fn parse_rows(
    rows: &[Vec<String>],
    mapping: &ColumnMapping,
) -> Result<Vec<SourceTeam>, Vec<String>> {
    let Some(headers) = rows.first() else {
        return Err(vec!["Row 1: header row is missing".to_owned()]);
    };
    let fields = [
        ("number", Some(&mapping.number)),
        ("univ", Some(&mapping.univ)),
        ("team", Some(&mapping.team)),
        ("con1", Some(&mapping.con1)),
        ("con2", Some(&mapping.con2)),
        ("con3", Some(&mapping.con3)),
        ("organizer_comment", mapping.organizer_comment.as_ref()),
        ("registration_status", Some(&mapping.registration_status)),
        ("registration_comment", Some(&mapping.registration_comment)),
    ];
    let mut errors = Vec::new();
    let mut indices = HashMap::new();
    let mut used = HashSet::new();
    for (logical, physical) in fields {
        let Some(physical) = physical else { continue };
        if physical.trim().is_empty() {
            errors.push(format!("Mapping {logical}: header name is empty"));
            continue;
        }
        if !used.insert(physical) {
            errors.push(format!(
                "Mapping {logical}: header {physical:?} is assigned more than once"
            ));
        }
        let matches: Vec<_> = headers
            .iter()
            .enumerate()
            .filter(|(_, h)| *h == physical)
            .collect();
        match matches.as_slice() {
            [(index, _)] => {
                indices.insert(logical, *index);
            }
            [] => errors.push(format!(
                "Row 1: mapped header {physical:?} for {logical} is missing"
            )),
            _ => errors.push(format!(
                "Row 1: mapped header {physical:?} for {logical} is duplicated"
            )),
        }
    }
    let mut material_indices = Vec::new();
    for physical in &mapping.material_columns {
        if physical.trim().is_empty() || !used.insert(physical) {
            errors.push(format!(
                "Material header {physical:?} is empty or assigned more than once"
            ));
            continue;
        }
        let matches: Vec<_> = headers
            .iter()
            .enumerate()
            .filter(|(_, h)| *h == physical)
            .collect();
        match matches.as_slice() {
            [(index, _)] => material_indices.push(*index),
            [] => errors.push(format!(
                "Row 1: mapped material header {physical:?} is missing"
            )),
            _ => errors.push(format!(
                "Row 1: mapped material header {physical:?} is duplicated"
            )),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let get = |row: &[String], logical: &str| -> String {
        indices
            .get(logical)
            .map(|&index| cell(row, index).to_owned())
            .unwrap_or_default()
    };
    let mut numbers = HashMap::new();
    let mut teams = Vec::new();
    for (offset, row) in rows.iter().enumerate().skip(1) {
        if row.iter().all(|value| value.trim().is_empty()) {
            continue;
        }
        let row_no = offset + 1;
        let number = get(row, "number").trim().to_owned();
        if number.len() != 3 || !number.bytes().all(|b| b.is_ascii_digit()) {
            errors.push(format!(
                "Row {row_no}: Number must be exactly three ASCII digits; got {number:?}"
            ));
            continue;
        }
        if let Some(previous) = numbers.insert(number.clone(), row_no) {
            errors.push(format!(
                "Row {row_no}: duplicate Number {number} (first at row {previous})"
            ));
        }
        if !get(row, "registration_status").trim().is_empty()
            || !get(row, "registration_comment").trim().is_empty()
            || material_indices
                .iter()
                .any(|&index| !cell(row, index).trim().is_empty())
        {
            errors.push(format!(
                "Row {row_no}: existing registration output requires administrative reconciliation"
            ));
        }
        let slots =
            [get(row, "con1"), get(row, "con2"), get(row, "con3")].map(|s| optional_slot(&s));
        let univ = get(row, "univ");
        let name = get(row, "team");
        let organizer_comment = get(row, "organizer_comment");
        let normalized = serde_json::to_vec(&(&number, &univ, &name, &organizer_comment, &slots))
            .expect("serializable source");
        let source_hash = format!("{:x}", Sha256::digest(normalized));
        teams.push(SourceTeam {
            row: row_no,
            number,
            univ,
            name,
            organizer_comment,
            slots,
            source_hash,
        });
    }
    if teams.is_empty() {
        errors.push("No team rows found".to_owned());
    }
    if errors.is_empty() {
        Ok(teams)
    } else {
        Err(errors)
    }
}

pub fn source_digest(config: &ImportConfig, teams: &[SourceTeam]) -> String {
    let mut fingerprints: Vec<_> = teams
        .iter()
        .map(|team| (&team.number, &team.source_hash))
        .collect();
    fingerprints.sort_by_key(|(number, _)| *number);
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(config, fingerprints)).expect("serializable preview"))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapping() -> ColumnMapping {
        ColumnMapping {
            number: "Number".into(),
            univ: "Univ".into(),
            team: "Team".into(),
            con1: "Con1".into(),
            con2: "Con2".into(),
            con3: "Con3".into(),
            organizer_comment: Some("Comment".into()),
            registration_status: "STATUS".into(),
            registration_comment: "REG_COMMENT".into(),
            last_updated: None,
            by_whom: None,
            material_columns: vec!["TRD".into()],
        }
    }

    fn rows() -> Vec<Vec<String>> {
        vec![
            vec![
                "Team",
                "Con2",
                "Number",
                "STATUS",
                "Univ",
                "Con1",
                "Con3",
                "Comment",
                "REG_COMMENT",
                "TRD",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            vec![
                "Northern Lights",
                "",
                "007",
                "",
                "Northbridge",
                "Avery Carter",
                "Robin Parker",
                "Bring consent",
                "",
                "",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        ]
    }

    #[test]
    fn maps_by_header_and_preserves_leading_zero_and_empty_slot() {
        let teams = parse_rows(&rows(), &mapping()).unwrap();
        assert_eq!(teams[0].number, "007");
        assert_eq!(teams[0].slots[1], None);
        assert_eq!(teams[0].organizer_comment, "Bring consent");
    }

    #[test]
    fn reports_bad_numbers_duplicates_and_populated_outputs() {
        let mut input = rows();
        input.push(input[1].clone());
        input.push(
            vec!["Another", "", "7", "", "", "", "", "", "", ""]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        input[1][3] = "REGISTRED".into();
        input[1][9] = "TRUE".into();
        let errors = parse_rows(&input, &mapping()).unwrap_err().join("\n");
        assert!(errors.contains("duplicate Number 007"));
        assert!(errors.contains("exactly three ASCII digits"));
        assert!(errors.contains("existing registration output"));
    }

    #[test]
    fn rejects_missing_or_duplicate_mapped_headers() {
        let mut input = rows();
        input[0][3] = "Team".into();
        let errors = parse_rows(&input, &mapping()).unwrap_err().join("\n");
        assert!(errors.contains("header \"Team\" for team is duplicated"));
        assert!(errors.contains("header \"STATUS\" for registration_status is missing"));
    }

    #[test]
    fn material_output_blocks_initial_import() {
        let mut input = rows();
        input[1][9] = "TRUE".into();
        let errors = parse_rows(&input, &mapping()).unwrap_err().join("\n");
        assert!(errors.contains("Row 2: existing registration output"));
    }
}
