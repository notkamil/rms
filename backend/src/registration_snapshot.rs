//! Durable registration state for team events. Unlike the editable conflict
//! snapshot, this includes inactive changes and explicit negative material marks.
//! Timestamps use UTC RFC 3339 strings with PostgreSQL's microsecond precision.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::registration_domain::{AbsenceReason, ChangeKind};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RegistrationSnapshot {
    pub contest_id: Uuid,
    pub team_id: Uuid,
    pub id: Uuid,
    pub version: i64,
    pub source_revision_at_registration: i64,
    pub organizer_comment_ack_hash: Option<String>,
    pub organizer_comment_ack_at: Option<String>,
    pub free_comment: String,
    pub registered_at: String,
    pub created_by_kind: String,
    pub created_by_id: Uuid,
    pub last_changed_by_kind: String,
    pub last_changed_by_id: Uuid,
    pub created_at: String,
    pub updated_at: String,
    pub slots: Vec<Slot>,
    pub participant_changes: Vec<ParticipantChange>,
    pub materials: Vec<Material>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Slot {
    pub team_id: Uuid,
    pub slot_no: i16,
    pub original_name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ParticipantChange {
    pub id: Uuid,
    pub registration_id: Uuid,
    pub slot_no: i16,
    pub active: bool,
    pub kind: ChangeKind,
    pub original_name_snapshot: String,
    pub absence_reason_code: Option<AbsenceReason>,
    pub absence_reason_details: Option<String>,
    pub absence_reason_text: Option<String>,
    pub replacement_name: Option<String>,
    pub replacement_surname: Option<String>,
    pub replacement_reason_text: Option<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Material {
    pub registration_id: Uuid,
    pub material_type_id: Uuid,
    pub key: String,
    pub received: bool,
    pub updated_at: String,
    pub updated_by: Option<Uuid>,
    pub updated_by_admin_id: Option<Uuid>,
}

/// Read through the caller's connection so a write can capture its own changes
/// before commit. A missing registration has no snapshot, even for a valid team.
pub async fn load(
    db: &mut PgConnection,
    contest_id: Uuid,
    team_id: Uuid,
) -> Result<Option<RegistrationSnapshot>, sqlx::Error> {
    let row = sqlx::query_scalar::<_, Json<RegistrationSnapshot>>(
        "SELECT snapshot FROM registration_snapshot_v1 WHERE contest_id = $1 AND team_id = $2",
    )
    .bind(contest_id)
    .bind(team_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|Json(snapshot)| snapshot))
}
