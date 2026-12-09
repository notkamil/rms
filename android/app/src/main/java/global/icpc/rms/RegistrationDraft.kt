package global.icpc.rms

import com.google.gson.JsonArray
import com.google.gson.JsonObject
import com.google.gson.JsonParser

internal data class ParticipantChangeDraft(
    val slotNo: Int,
    val kind: String,
    val absenceReasonText: String = "",
    val replacementReasonText: String = "",
    val replacementName: String = "",
    val replacementSurname: String = "",
) {
    fun isValid(): Boolean = when (kind) {
        "absent" -> absenceReasonText.isNotBlank() && replacementReasonText.isBlank() &&
            replacementName.isBlank() && replacementSurname.isBlank()
        "replacement" -> absenceReasonText.isBlank() &&
            (replacementName.isNotBlank() || replacementSurname.isNotBlank())
        else -> false
    }
}

internal data class RegistrationDraft(
    val organizerCommentAcknowledged: Boolean = false,
    val participantChanges: List<ParticipantChangeDraft> = emptyList(),
    val freeComment: String = "",
    val receivedMaterials: Set<String> = emptySet(),
) {
    fun changeFor(slotNo: Int): ParticipantChangeDraft? = participantChanges.firstOrNull { it.slotNo == slotNo }

    fun withChange(slotNo: Int, change: ParticipantChangeDraft?): RegistrationDraft =
        copy(participantChanges = (participantChanges.filterNot { it.slotNo == slotNo } + listOfNotNull(change)).sortedBy { it.slotNo })

    fun withMaterial(key: String, received: Boolean): RegistrationDraft =
        copy(receivedMaterials = if (received) receivedMaterials + key else receivedMaterials - key)

    fun canContinue(team: Team): Boolean =
        (team.organizerComment.isBlank() || organizerCommentAcknowledged) &&
            participantChanges.map { it.slotNo }.distinct().size == participantChanges.size &&
            participantChanges.all { change ->
                change.slotNo in 1..3 && team.slots.getOrNull(change.slotNo - 1)?.isNotBlank() == true && change.isValid()
            }

    fun hasChanges(): Boolean = organizerCommentAcknowledged || participantChanges.isNotEmpty() || freeComment.isNotEmpty() || receivedMaterials.isNotEmpty()

    fun status(): String = if (participantChanges.isEmpty() && freeComment.isBlank()) "REGISTRED" else "REG WITH COMM"

    fun finalComment(team: Team): String {
        val technical = participantChanges.sortedBy { it.slotNo }.map { change ->
            val original = team.slots[change.slotNo - 1].orEmpty()
            when (change.kind) {
                "absent" -> "Not competing: $original (${change.absenceReasonText.trim()})"
                else -> {
                    val replacement = listOf(change.replacementName.trim(), change.replacementSurname.trim())
                        .filter { it.isNotEmpty() }.joinToString(" ")
                    val reason = change.replacementReasonText.trim().takeIf { it.isNotEmpty() }?.let { " ($it)" }.orEmpty()
                    "Replacement: $original → $replacement$reason"
                }
            }
        }
        return (technical + listOfNotNull(freeComment.trim().takeIf { it.isNotEmpty() })).joinToString("\n")
    }
}

internal fun registrationDraftToJson(draft: RegistrationDraft): String = JsonObject().apply {
    addProperty("organizer_comment_ack", draft.organizerCommentAcknowledged)
    addProperty("free_comment", draft.freeComment)
    add("received_materials", JsonArray().also { array -> draft.receivedMaterials.sorted().forEach { array.add(it) } })
    add("participant_changes", JsonArray().also { array ->
        draft.participantChanges.forEach { change ->
            array.add(JsonObject().apply {
                addProperty("slot_no", change.slotNo)
                addProperty("kind", change.kind)
                if (change.absenceReasonText.isNotEmpty()) addProperty("absence_reason_text", change.absenceReasonText)
                if (change.replacementReasonText.isNotEmpty()) addProperty("replacement_reason_text", change.replacementReasonText)
                if (change.replacementName.isNotEmpty()) addProperty("replacement_name", change.replacementName)
                if (change.replacementSurname.isNotEmpty()) addProperty("replacement_surname", change.replacementSurname)
            })
        }
    })
}.toString()

internal fun registrationDraftFromJson(json: String): RegistrationDraft {
    val root = JsonParser.parseString(json).asJsonObject
    return RegistrationDraft(
        organizerCommentAcknowledged = root.get("organizer_comment_ack")?.takeUnless { it.isJsonNull }?.asBoolean ?: false,
        freeComment = root.get("free_comment")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
        receivedMaterials = root.getAsJsonArray("received_materials")?.map { it.asString }?.toSet().orEmpty(),
        participantChanges = root.getAsJsonArray("participant_changes")?.map { element ->
            val item = element.asJsonObject
            ParticipantChangeDraft(
                slotNo = item.get("slot_no").asInt,
                kind = item.get("kind").asString,
                absenceReasonText = item.get("absence_reason_text")?.takeUnless { it.isJsonNull }?.asString
                    ?: legacyAbsenceReason(
                        item.get("absence_reason_code")?.takeUnless { it.isJsonNull }?.asString,
                        item.get("absence_reason_details")?.takeUnless { it.isJsonNull }?.asString,
                    ),
                replacementReasonText = item.get("replacement_reason_text")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                replacementName = item.get("replacement_name")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
                replacementSurname = item.get("replacement_surname")?.takeUnless { it.isJsonNull }?.asString.orEmpty(),
            )
        }.orEmpty(),
    )
}

internal fun legacyAbsenceReason(code: String?, details: String?): String {
    val label = when (code) {
        "ill" -> "Ill"
        "not_coming" -> "Will not attend"
        "unknown" -> "Unknown"
        "other" -> "Other"
        else -> return ""
    }
    return details?.trim()?.takeIf { it.isNotEmpty() }?.let { "$label: $it" } ?: label
}
