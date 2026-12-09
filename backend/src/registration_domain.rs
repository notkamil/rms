use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Absent,
    Replacement,
}

impl ChangeKind {
    pub fn as_db(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Replacement => "replacement",
        }
    }

    pub fn from_db(raw: &str) -> Result<Self, String> {
        match raw {
            "absent" => Ok(Self::Absent),
            "replacement" => Ok(Self::Replacement),
            _ => Err(format!("unknown participant change kind: {raw}")),
        }
    }
}

// Retained for deserializing and hashing operations created by older APKs.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AbsenceReason {
    Ill,
    NotComing,
    Unknown,
    Other,
}

impl AbsenceReason {
    pub fn as_db(self) -> &'static str {
        match self {
            Self::Ill => "ill",
            Self::NotComing => "not_coming",
            Self::Unknown => "unknown",
            Self::Other => "other",
        }
    }

    pub fn from_db(raw: &str) -> Result<Self, String> {
        match raw {
            "ill" => Ok(Self::Ill),
            "not_coming" => Ok(Self::NotComing),
            "unknown" => Ok(Self::Unknown),
            "other" => Ok(Self::Other),
            _ => Err(format!("unknown absence reason: {raw}")),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ill => "Ill",
            Self::NotComing => "Will not attend",
            Self::Unknown => "Unknown",
            Self::Other => "Other",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ParticipantChangeInput {
    pub slot_no: i16,
    pub kind: ChangeKind,
    #[serde(default)]
    pub absence_reason_code: Option<AbsenceReason>,
    #[serde(default)]
    pub absence_reason_details: Option<String>,
    #[serde(default)]
    pub replacement_name: Option<String>,
    #[serde(default)]
    pub replacement_surname: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absence_reason_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_reason_text: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct RecordedChange {
    pub slot_no: i16,
    pub kind: ChangeKind,
    pub original_name_snapshot: String,
    pub absence_reason_text: Option<String>,
    pub replacement_reason_text: Option<String>,
    pub replacement_name: Option<String>,
    pub replacement_surname: Option<String>,
}

fn nonblank(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn legacy_reason(code: Option<AbsenceReason>, details: Option<&str>) -> Option<String> {
    code.map(|code| match nonblank(details) {
        Some(detail) => format!("{}: {detail}", code.label()),
        None => code.label().to_owned(),
    })
}

pub fn validate_changes(
    slots: &[Option<String>; 3],
    input: &[ParticipantChangeInput],
) -> Result<Vec<RecordedChange>, &'static str> {
    let mut seen = [false; 3];
    let mut changes = Vec::with_capacity(input.len());
    for change in input {
        if !(1..=3).contains(&change.slot_no) {
            return Err("invalid_slot");
        }
        let index = (change.slot_no - 1) as usize;
        if seen[index] {
            return Err("duplicate_slot_change");
        }
        seen[index] = true;
        let Some(original) = slots[index].as_ref().filter(|name| !name.trim().is_empty()) else {
            return Err("empty_slot_change");
        };
        let reason_text = nonblank(change.absence_reason_text.as_deref());
        let replacement_reason = nonblank(change.replacement_reason_text.as_deref());
        let replacement_name = nonblank(change.replacement_name.as_deref());
        let replacement_surname = nonblank(change.replacement_surname.as_deref());
        let absence_reason = match change.kind {
            ChangeKind::Absent => {
                if replacement_name.is_some()
                    || replacement_surname.is_some()
                    || replacement_reason.is_some()
                    || (reason_text.is_some() && change.absence_reason_code.is_some())
                    || (change.absence_reason_code.is_none()
                        && nonblank(change.absence_reason_details.as_deref()).is_some())
                {
                    return Err("invalid_absence_fields");
                }
                reason_text
                    .or_else(|| {
                        legacy_reason(
                            change.absence_reason_code,
                            change.absence_reason_details.as_deref(),
                        )
                    })
                    .ok_or("absence_reason_required")?
            }
            ChangeKind::Replacement => {
                if reason_text.is_some()
                    || change.absence_reason_code.is_some()
                    || nonblank(change.absence_reason_details.as_deref()).is_some()
                    || (replacement_name.is_none() && replacement_surname.is_none())
                {
                    return Err("invalid_replacement_fields");
                }
                String::new()
            }
        };
        changes.push(RecordedChange {
            slot_no: change.slot_no,
            kind: change.kind,
            original_name_snapshot: original.clone(),
            absence_reason_text: (change.kind == ChangeKind::Absent).then_some(absence_reason),
            replacement_reason_text: replacement_reason,
            replacement_name,
            replacement_surname,
        });
    }
    changes.sort_by_key(|change| change.slot_no);
    Ok(changes)
}

pub fn registration_status(changes: &[RecordedChange], free_comment: &str) -> &'static str {
    if changes.is_empty() && free_comment.trim().is_empty() {
        "REGISTRED"
    } else {
        "REG WITH COMM"
    }
}

pub fn registration_comment(changes: &[RecordedChange], free_comment: &str) -> String {
    let mut lines = Vec::with_capacity(changes.len() + 1);
    for change in changes {
        let line = match change.kind {
            ChangeKind::Absent => format!(
                "Not competing: {} ({})",
                change.original_name_snapshot,
                change
                    .absence_reason_text
                    .as_deref()
                    .expect("validated absence has a reason"),
            ),
            ChangeKind::Replacement => {
                let replacement = [
                    change.replacement_name.as_deref(),
                    change.replacement_surname.as_deref(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
                let reason = change
                    .replacement_reason_text
                    .as_deref()
                    .map(|text| format!(" ({text})"))
                    .unwrap_or_default();
                format!(
                    "Replacement: {} → {replacement}{reason}",
                    change.original_name_snapshot
                )
            }
        };
        lines.push(line);
    }
    if !free_comment.trim().is_empty() {
        lines.push(free_comment.trim().to_owned());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots() -> [Option<String>; 3] {
        [Some("Ada Mercer".into()), Some("Leo Voss".into()), None]
    }

    fn change(slot_no: i16, kind: ChangeKind) -> ParticipantChangeInput {
        ParticipantChangeInput {
            slot_no,
            kind,
            absence_reason_code: None,
            absence_reason_details: None,
            replacement_name: None,
            replacement_surname: None,
            absence_reason_text: None,
            replacement_reason_text: None,
        }
    }

    #[test]
    fn text_reasons_and_english_fragments() {
        let changes = validate_changes(
            &slots(),
            &[
                ParticipantChangeInput {
                    replacement_name: Some("Nina".into()),
                    replacement_reason_text: Some("Approved swap".into()),
                    ..change(2, ChangeKind::Replacement)
                },
                ParticipantChangeInput {
                    absence_reason_text: Some("Ill".into()),
                    ..change(1, ChangeKind::Absent)
                },
            ],
        )
        .unwrap();
        assert_eq!(
            registration_comment(&changes, "Volunteer note"),
            "Not competing: Ada Mercer (Ill)\nReplacement: Leo Voss → Nina (Approved swap)\nVolunteer note"
        );
        assert_eq!(registration_status(&changes, ""), "REG WITH COMM");
        let without_reason = validate_changes(
            &slots(),
            &[ParticipantChangeInput {
                replacement_surname: Some("Cole".into()),
                ..change(2, ChangeKind::Replacement)
            }],
        )
        .unwrap();
        assert_eq!(
            registration_comment(&without_reason, ""),
            "Replacement: Leo Voss → Cole"
        );
    }

    #[test]
    fn requires_absence_reason_and_nonempty_replacement_name() {
        assert_eq!(
            validate_changes(&slots(), &[change(1, ChangeKind::Absent)]),
            Err("absence_reason_required")
        );
        assert_eq!(
            validate_changes(
                &slots(),
                &[ParticipantChangeInput {
                    absence_reason_text: Some("  ".into()),
                    ..change(1, ChangeKind::Absent)
                }]
            ),
            Err("absence_reason_required")
        );
        assert_eq!(
            validate_changes(&slots(), &[change(2, ChangeKind::Replacement)]),
            Err("invalid_replacement_fields")
        );
    }

    #[test]
    fn legacy_reason_is_readable_and_old_input_shape_is_retained() {
        let legacy = ParticipantChangeInput {
            absence_reason_code: Some(AbsenceReason::Ill),
            absence_reason_details: Some("doctor's note".into()),
            ..change(1, ChangeKind::Absent)
        };
        let value = serde_json::to_value(&legacy).unwrap();
        assert!(value.get("absence_reason_text").is_none());
        assert_eq!(
            validate_changes(&slots(), &[legacy]).unwrap()[0]
                .absence_reason_text
                .as_deref(),
            Some("Ill: doctor's note")
        );
    }
}
