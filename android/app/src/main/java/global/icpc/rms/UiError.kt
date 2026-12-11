package global.icpc.rms

import android.content.Context

internal fun operationReasonLabel(context: Context, code: String?): String {
    val resource = when (code) {
        "team_not_found" -> R.string.reason_team_not_found
        "registration_not_found" -> R.string.reason_registration_not_found
        "already_registered" -> R.string.reason_already_registered
        "base_version_mismatch" -> R.string.reason_version_mismatch
        "source_revision_changed" -> R.string.reason_source_changed
        "organizer_comment_ack_required" -> R.string.reason_ack_required
        "invalid_material_type" -> R.string.reason_invalid_material
        "no_changes" -> R.string.reason_no_changes
        "invalid_slot", "duplicate_slot_change", "empty_slot_change", "invalid_absence_fields",
        "absence_reason_required", "invalid_replacement_fields" -> R.string.reason_invalid_participant
        "operation_id_reused" -> R.string.reason_operation_reused
        "permission_denied", "hall_admission_permission_required" -> R.string.reason_permission_denied
        "team_disqualified" -> R.string.admission_banned
        "hall_admission_disabled" -> R.string.team_state_disabled
        "confirm_unregistered_required", "confirm_repeat_required", "stale_team_state" -> R.string.admission_review
        "invalid_materials_command", "invalid_comment_command" -> R.string.reason_invalid_request
        else -> return context.getString(R.string.reason_unknown_response, code ?: "?")
    }
    return context.getString(resource)
}
