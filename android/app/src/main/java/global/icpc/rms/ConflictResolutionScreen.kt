package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import java.time.Instant
import kotlinx.coroutines.launch

internal enum class ConflictChoice { Server, Phone, Manual }

internal enum class ConflictSlotField { Kind, AbsenceReason, ReplacementReason, ReplacementName, ReplacementSurname }

internal data class ConflictSlotFieldKey(val slotNo: Int, val field: ConflictSlotField)

internal fun conflictSlotValue(change: ParticipantChangeDraft?, field: ConflictSlotField): String = when (field) {
    ConflictSlotField.Kind -> change?.kind.orEmpty()
    ConflictSlotField.AbsenceReason -> change?.absenceReasonText.orEmpty()
    ConflictSlotField.ReplacementReason -> change?.replacementReasonText.orEmpty()
    ConflictSlotField.ReplacementName -> change?.replacementName.orEmpty()
    ConflictSlotField.ReplacementSurname -> change?.replacementSurname.orEmpty()
}

internal fun chosenConflictSlot(
    slotNo: Int,
    current: ParticipantChangeDraft?,
    proposed: ParticipantChangeDraft?,
    choices: Map<ConflictSlotFieldKey, ConflictChoice>,
    manualValues: Map<ConflictSlotFieldKey, String>,
): ParticipantChangeDraft? {
    fun value(field: ConflictSlotField): String {
        val key = ConflictSlotFieldKey(slotNo, field)
        return when (choices[key] ?: ConflictChoice.Server) {
            ConflictChoice.Server -> conflictSlotValue(current, field)
            ConflictChoice.Phone -> conflictSlotValue(proposed, field)
            ConflictChoice.Manual -> manualValues[key].orEmpty()
        }
    }
    val kind = value(ConflictSlotField.Kind)
    if (kind.isBlank()) return null
    return ParticipantChangeDraft(slotNo, kind,
        absenceReasonText = value(ConflictSlotField.AbsenceReason),
        replacementReasonText = value(ConflictSlotField.ReplacementReason),
        replacementName = value(ConflictSlotField.ReplacementName),
        replacementSurname = value(ConflictSlotField.ReplacementSurname))
}

internal fun chosenConflictDraft(
    conflict: RegistrationConflict,
    commentChoice: ConflictChoice,
    manualComment: String,
    materialsChoice: ConflictChoice,
    manualMaterials: Set<String>,
    slotChoices: Map<ConflictSlotFieldKey, ConflictChoice>,
    manualValues: Map<ConflictSlotFieldKey, String>,
): RegistrationDraft {
    val current = conflict.current.draft
    val proposed = conflict.proposed.draft
    val changes = (1..3).mapNotNull { slot -> chosenConflictSlot(slot,
        current.changeFor(slot), proposed.changeFor(slot), slotChoices, manualValues) }
    return RegistrationDraft(organizerCommentAcknowledged = true,
        freeComment = when (commentChoice) {
            ConflictChoice.Server -> current.freeComment
            ConflictChoice.Phone -> proposed.freeComment
            ConflictChoice.Manual -> manualComment
        },
        receivedMaterials = when (materialsChoice) {
            ConflictChoice.Server -> current.receivedMaterials
            ConflictChoice.Phone -> proposed.receivedMaterials
            ConflictChoice.Manual -> manualMaterials
        }, participantChanges = changes)
}

internal fun allConflictDifferencesReviewed(
    conflict: RegistrationConflict,
    commentChoice: ConflictChoice?,
    materialsChoice: ConflictChoice?,
    slotChoices: Map<ConflictSlotFieldKey, ConflictChoice>,
): Boolean {
    val current = conflict.current.draft
    val proposed = conflict.proposed.draft
    return (current.freeComment == proposed.freeComment || commentChoice != null) &&
        (current.receivedMaterials == proposed.receivedMaterials || materialsChoice != null) &&
        (1..3).all { slot -> ConflictSlotField.entries.all { field ->
            conflictSlotValue(current.changeFor(slot), field) == conflictSlotValue(proposed.changeFor(slot), field) ||
                slotChoices[ConflictSlotFieldKey(slot, field)] != null
        } }
}

@Composable
private fun ConflictChoices(value: ConflictChoice?, onChange: (ConflictChoice) -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        ConflictChoice.entries.forEach { choice ->
            FilterChip(selected = value == choice, onClick = { onChange(choice) },
                label = { Text(stringResource(when (choice) {
                    ConflictChoice.Server -> R.string.conflict_use_server
                    ConflictChoice.Phone -> R.string.conflict_use_phone
                    ConflictChoice.Manual -> R.string.conflict_enter_manually
                })) })
        }
    }
}

@Composable
private fun ConflictValue(label: String, value: String, different: Boolean) {
    Text("$label: ${value.ifBlank { stringResource(R.string.empty_value) }}",
        color = if (different) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
        style = MaterialTheme.typography.bodyMedium)
}

@Composable
private fun ConflictSlotFieldEditor(
    key: ConflictSlotFieldKey,
    base: ParticipantChangeDraft?,
    current: ParticipantChangeDraft?,
    proposed: ParticipantChangeDraft?,
    choice: ConflictChoice?,
    manualValue: String,
    canRegister: Boolean,
    onChoice: (ConflictChoice) -> Unit,
    onManualValue: (String) -> Unit,
) {
    val label = stringResource(when (key.field) {
        ConflictSlotField.Kind -> R.string.conflict_field_kind
        ConflictSlotField.AbsenceReason -> R.string.conflict_field_absence_reason
        ConflictSlotField.ReplacementReason -> R.string.conflict_field_replacement_reason
        ConflictSlotField.ReplacementName -> R.string.new_first_name
        ConflictSlotField.ReplacementSurname -> R.string.new_surname
    })
    val baseValue = conflictSlotValue(base, key.field)
    val currentValue = conflictSlotValue(current, key.field)
    val proposedValue = conflictSlotValue(proposed, key.field)
    val differs = baseValue != currentValue || currentValue != proposedValue
    var expanded by remember(key, baseValue, currentValue, proposedValue) { mutableStateOf(differs) }
    fun display(value: String): String = if (key.field == ConflictSlotField.Kind) when (value) {
        "absent" -> "Will not compete"
        "replacement" -> "Replacement"
        else -> "—"
    } else value.ifBlank { "—" }

    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, style = MaterialTheme.typography.labelLarge)
        if (!expanded) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(display(currentValue), modifier = Modifier.weight(1f),
                    style = MaterialTheme.typography.bodyMedium)
                if (canRegister) TextButton(onClick = { expanded = true }) { Text(stringResource(R.string.edit)) }
            }
        } else {
            ConflictValue(stringResource(R.string.conflict_base), display(baseValue), baseValue != currentValue)
            ConflictValue(stringResource(R.string.conflict_server), display(currentValue), currentValue != proposedValue)
            ConflictValue(stringResource(R.string.conflict_phone), display(proposedValue), currentValue != proposedValue)
            if (canRegister) ConflictChoices(if (currentValue == proposedValue) choice ?: ConflictChoice.Server else choice, onChoice)
            if (canRegister && choice == ConflictChoice.Manual) {
                if (key.field == ConflictSlotField.Kind) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf("" to R.string.conflict_kind_none,
                            "absent" to R.string.conflict_kind_absent,
                            "replacement" to R.string.conflict_kind_replacement).forEach { (kind, labelId) ->
                            FilterChip(selected = manualValue == kind, onClick = { onManualValue(kind) },
                                label = { Text(stringResource(labelId)) })
                        }
                    }
                } else {
                    OutlinedTextField(value = manualValue, onValueChange = onManualValue,
                        label = { Text(label) }, modifier = Modifier.fillMaxWidth())
                }
            }
        }
    }
}

@Composable
internal fun ConflictResolutionScreen(
    identity: InstallationIdentity,
    operation: OutgoingOperation,
    team: Team?,
    materialTypes: List<MaterialType>,
    displayOffsetMinutes: Int,
    localState: LocalStateRepository,
    canRegister: Boolean,
    onBack: () -> Unit,
    onQueued: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var conflict by remember(operation.operationId) { mutableStateOf<RegistrationConflict?>(null) }
    var loading by remember(operation.operationId) { mutableStateOf(true) }
    var error by remember(operation.operationId) { mutableStateOf<String?>(null) }
    var commentChoice by remember(operation.operationId) { mutableStateOf<ConflictChoice?>(null) }
    var materialsChoice by remember(operation.operationId) { mutableStateOf<ConflictChoice?>(null) }
    var slotChoices by remember(operation.operationId) { mutableStateOf<Map<ConflictSlotFieldKey, ConflictChoice>>(emptyMap()) }
    var manualComment by remember(operation.operationId) { mutableStateOf("") }
    var manualMaterials by remember(operation.operationId) { mutableStateOf<Set<String>>(emptySet()) }
    var manualValues by remember(operation.operationId) { mutableStateOf<Map<ConflictSlotFieldKey, String>>(emptyMap()) }
    var saving by remember(operation.operationId) { mutableStateOf(false) }
    var discardPrompt by remember(operation.operationId) { mutableStateOf(false) }

    fun back() {
        if (commentChoice != null || materialsChoice != null ||
            slotChoices.isNotEmpty()) discardPrompt = true else onBack()
    }
    BackHandler { if (!saving) back() }
    if (discardPrompt) AlertDialog(onDismissRequest = { discardPrompt = false },
        title = { Text(stringResource(R.string.discard_registration_edits)) },
        text = { Text(stringResource(R.string.discard_draft_explanation)) },
        confirmButton = { TextButton(onClick = { discardPrompt = false; onBack() }) { Text(stringResource(R.string.discard_draft)) } },
        dismissButton = { TextButton(onClick = { discardPrompt = false }) { Text(stringResource(R.string.keep_editing)) } })

    LaunchedEffect(operation.operationId) {
        loading = true
        try {
            conflict = localState.conflict(identity, requireNotNull(operation.contestId), operation.operationId)
            error = null
        } catch (cause: Exception) {
            error = cause.message ?: "Conflict could not be loaded"
        } finally { loading = false }
    }

    val editableTeam = team ?: conflict?.sourceTeam
    val detail = conflict
    val chosen = detail?.let { chosenConflictDraft(it, commentChoice ?: ConflictChoice.Server, manualComment,
        materialsChoice ?: ConflictChoice.Server, manualMaterials, slotChoices, manualValues) }
    Column(Modifier.fillMaxSize()) {
      Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),
          verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.conflict_review_title), style = MaterialTheme.typography.headlineSmall)
        if (loading) Text(stringResource(R.string.sync_before_after_loading))
        if (error != null) Text(error!!, color = MaterialTheme.colorScheme.error)
        if (detail == null) return@Column
        Text("${detail.teamNumber} · ${detail.author}", style = MaterialTheme.typography.titleLarge)
        Text(stringResource(R.string.conflict_current_author, detail.currentAuthor.ifBlank { stringResource(R.string.sync_not_set) }),
            style = MaterialTheme.typography.bodyMedium)
        Text(stringResource(R.string.conflict_versions, detail.base.version, detail.current.version),
            style = MaterialTheme.typography.bodyMedium)
        detail.currentAcceptedAt?.let { acceptedAt ->
            val millis = runCatching { Instant.parse(acceptedAt).toEpochMilli() }.getOrNull()
            if (millis != null) Text(stringResource(R.string.conflict_current_time,
                displayTime(millis, displayOffsetMinutes)))
        }
        if (detail.resolvedAt != null) {
            Text(stringResource(R.string.conflict_already_resolved))
            return@Column
        }
        val base = detail.base.draft
        val current = detail.current.draft
        val proposed = detail.proposed.draft
        Text(stringResource(R.string.volunteer_comment), style = MaterialTheme.typography.titleMedium)
        ConflictValue(stringResource(R.string.conflict_base), base.freeComment, base.freeComment != current.freeComment)
        ConflictValue(stringResource(R.string.conflict_server), current.freeComment, current.freeComment != proposed.freeComment)
        ConflictValue(stringResource(R.string.conflict_phone), proposed.freeComment, current.freeComment != proposed.freeComment)
        if (canRegister) ConflictChoices(if (current.freeComment == proposed.freeComment) commentChoice ?: ConflictChoice.Server else commentChoice, onChange = {
            commentChoice = it
            if (it == ConflictChoice.Manual) manualComment = current.freeComment
        })
        if (canRegister && commentChoice == ConflictChoice.Manual) OutlinedTextField(value = manualComment,
            onValueChange = { manualComment = it }, label = { Text(stringResource(R.string.volunteer_comment)) },
            modifier = Modifier.fillMaxWidth())

        Text(stringResource(R.string.sync_field_materials), style = MaterialTheme.typography.titleMedium)
        fun showMaterials(values: Set<String>) = values.sorted().joinToString().ifBlank { "—" }
        ConflictValue(stringResource(R.string.conflict_base), showMaterials(base.receivedMaterials),
            base.receivedMaterials != current.receivedMaterials)
        ConflictValue(stringResource(R.string.conflict_server), showMaterials(current.receivedMaterials),
            current.receivedMaterials != proposed.receivedMaterials)
        ConflictValue(stringResource(R.string.conflict_phone), showMaterials(proposed.receivedMaterials),
            current.receivedMaterials != proposed.receivedMaterials)
        if (canRegister) ConflictChoices(if (current.receivedMaterials == proposed.receivedMaterials) materialsChoice ?: ConflictChoice.Server else materialsChoice, onChange = {
            materialsChoice = it
            if (it == ConflictChoice.Manual) manualMaterials = current.receivedMaterials
        })
        if (canRegister && materialsChoice == ConflictChoice.Manual) {
            (materialTypes.filter { it.enabled }.map(MaterialType::key) + base.receivedMaterials +
                current.receivedMaterials + proposed.receivedMaterials).distinct().sorted().forEach { key ->
                Row { Checkbox(checked = key in manualMaterials,
                    onCheckedChange = { checked -> manualMaterials = if (checked) manualMaterials + key else manualMaterials - key })
                    Text(key) }
            }
        }

        (1..3).forEach { slotNo ->
            Text(stringResource(R.string.contestant_slot, slotNo,
                editableTeam?.slots?.getOrNull(slotNo - 1) ?: stringResource(R.string.empty_value)),
                style = MaterialTheme.typography.titleMedium)
            val old = base.changeFor(slotNo)
            val server = current.changeFor(slotNo)
            val phone = proposed.changeFor(slotNo)
            if (old == null && server == null && phone == null) {
                Text(stringResource(R.string.conflict_no_participant_change),
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            } else {
                ConflictSlotField.entries.forEach { field ->
                    val key = ConflictSlotFieldKey(slotNo, field)
                    ConflictSlotFieldEditor(key, old, server, phone, slotChoices[key], manualValues[key].orEmpty(), canRegister,
                        onChoice = { selected ->
                            slotChoices = slotChoices + (key to selected)
                            if (selected == ConflictChoice.Manual && key !in manualValues) {
                                manualValues = manualValues + (key to conflictSlotValue(server, field))
                            }
                        },
                        onManualValue = { value -> manualValues = manualValues + (key to value) })
                }
            }
            HorizontalDivider()
        }
      }
      if (canRegister && detail != null && detail.resolvedAt == null && chosen != null) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SyncBackButton(::back, Modifier.weight(1f), enabled = !saving)
            Button(onClick = {
                saving = true
                scope.launch {
                    try {
                        localState.resolveConflict(identity, detail, chosen)
                        onQueued()
                    } catch (cause: Exception) { error = cause.message ?: "Could not save resolution" }
                    finally { saving = false }
                }
            }, enabled = !saving && editableTeam != null && chosen.canContinue(editableTeam) &&
                allConflictDifferencesReviewed(detail, commentChoice, materialsChoice, slotChoices),
                modifier = Modifier.weight(1f).height(64.dp)) {
                Text(stringResource(R.string.conflict_resolve))
            }
        }
      } else {
        SyncBackButton(::back, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            enabled = !saving)
      }
    }
}
