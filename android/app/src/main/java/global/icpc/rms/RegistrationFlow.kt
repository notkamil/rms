package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import java.util.UUID

private val registrationActionHeight = 64.dp

@Composable
internal fun RegistrationFlow(
    team: Team,
    materialTypes: List<MaterialType>,
    automaticBadgesConfigured: Boolean,
    editing: Boolean,
    checkInInputMode: Boolean = false,
    prefillDraft: RegistrationDraft? = null,
    confirmRegistration: suspend (Team, String, RegistrationDraft) -> ConfirmationResult,
    saveChanges: suspend (Team, String, RegistrationDraft) -> ConfirmationResult,
    onExit: () -> Unit,
    onFinished: (String) -> Unit,
) {
    val context = LocalContext.current
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val scope = rememberCoroutineScope()
    val initialDraft = remember(team.id, editing) {
        if (editing) RegistrationDraft(
            organizerCommentAcknowledged = true,
            participantChanges = team.participantChanges,
            freeComment = team.freeComment,
            receivedMaterials = team.receivedMaterials,
        ) else RegistrationDraft()
    }
    val baseVersion = remember(team.id, editing) { team.registrationVersion ?: 0L }
    var step by remember(team.id) { mutableIntStateOf(0) }
    var draftJson by remember(team.id, editing, prefillDraft) {
        mutableStateOf(registrationDraftToJson(prefillDraft ?: initialDraft))
    }
    val draft = remember(draftJson) { registrationDraftFromJson(draftJson) }
    val keyboardVisible = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    var inputFocused by remember { mutableStateOf(false) }
    fun dismissInput() {
        keyboardController?.hide()
        focusManager.clearFocus(force = true)
        inputFocused = false
    }
    LaunchedEffect(keyboardVisible) {
        if (checkInInputMode && !keyboardVisible) focusManager.clearFocus()
    }
    fun updateDraft(updated: RegistrationDraft) { draftJson = registrationDraftToJson(updated) }
    var discardPrompt by remember(team.id) { mutableStateOf(false) }
    var pendingOperationId by remember(team.id) { mutableStateOf<String?>(null) }
    var pendingSourceRevision by remember(team.id) { mutableStateOf<Long?>(null) }
    var pendingDraftJson by remember(team.id) { mutableStateOf<String?>(null) }
    var confirming by remember { mutableStateOf(false) }
    var resultMessage by remember(team.id) { mutableStateOf<String?>(null) }
    var editingSlot by remember(team.id) { mutableStateOf<Int?>(null) }
    var slotDraftJson by remember(team.id) { mutableStateOf<String?>(null) }
    val slotDraft = slotDraftJson?.let { registrationDraftFromJson(it).participantChanges.singleOrNull() }
    fun updateSlotDraft(change: ParticipantChangeDraft?) {
        slotDraftJson = change?.let { registrationDraftToJson(RegistrationDraft(participantChanges = listOf(it))) }
    }

    fun back() {
        if (editingSlot != null) {
            editingSlot = null
            updateSlotDraft(null)
        } else if (step > 0) {
            step--
        } else if (pendingOperationId != null || draft != initialDraft) {
            discardPrompt = true
        } else {
            onExit()
        }
    }

    BackHandler { if (!confirming) {
        if (checkInInputMode && keyboardVisible) dismissInput() else back()
    } }
    if (discardPrompt) {
        AlertDialog(
            onDismissRequest = { discardPrompt = false },
            title = { Text(stringResource(if (editing) R.string.discard_registration_edits else R.string.discard_registration_draft)) },
            text = { Text(stringResource(R.string.discard_draft_explanation)) },
            confirmButton = {
                TextButton(onClick = { discardPrompt = false; onExit() }) { Text(stringResource(R.string.discard_draft)) }
            },
            dismissButton = {
                TextButton(onClick = { discardPrompt = false }) { Text(stringResource(R.string.keep_editing)) }
            },
        )
    }

    if (editingSlot != null && slotDraft != null) {
        ParticipantChangeForm(
            team = team,
            change = slotDraft!!,
            checkInInputMode = checkInInputMode,
            onChange = ::updateSlotDraft,
            onCancel = { editingSlot = null; updateSlotDraft(null) },
            onSave = {
                updateDraft(draft.withChange(editingSlot!!, slotDraft))
                editingSlot = null
                updateSlotDraft(null)
            },
        )
        return
    }

    Column(Modifier.fillMaxSize().dismissCheckInInputOnBlankTap(checkInInputMode, ::dismissInput)) {
        Column(
            modifier = Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(stringResource(R.string.registration_step_title,
                stringResource(if (editing) R.string.edit_registration_title else R.string.registration_title), step + 1),
                style = MaterialTheme.typography.headlineSmall)
            Text(stringResource(R.string.team_title, team.number, team.name), style = MaterialTheme.typography.titleLarge)
            Text(team.univ)

            when (step) {
                0 -> {
                    team.slots.forEachIndexed { index, slot ->
                        ParticipantSlotEditor(
                            slotNo = index + 1,
                            originalName = slot,
                            change = draft.changeFor(index + 1),
                            enabled = pendingOperationId == null,
                            onChange = { change -> updateDraft(draft.withChange(index + 1, change)) },
                            onEdit = { change ->
                                updateSlotDraft(change)
                                editingSlot = index + 1
                            },
                        )
                    }
                    if (team.organizerComment.isNotBlank()) {
                        Text(stringResource(R.string.organizer_comment, team.organizerComment), style = MaterialTheme.typography.titleMedium)
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(
                                checked = draft.organizerCommentAcknowledged,
                                onCheckedChange = { updateDraft(draft.copy(organizerCommentAcknowledged = it)) },
                                enabled = pendingOperationId == null,
                                modifier = Modifier.testTag("organizer-ack"),
                            )
                            Text(stringResource(R.string.organizer_action_completed))
                        }
                    }
                }
                1 -> {
                    if (materialTypes.none { it.enabled }) Text(stringResource(R.string.no_materials_configured))
                    materialTypes.filter { it.enabled }.forEach { material ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Checkbox(
                                checked = material.key in draft.receivedMaterials,
                                onCheckedChange = { updateDraft(draft.withMaterial(material.key, it)) },
                                enabled = pendingOperationId == null,
                                modifier = Modifier.testTag("material-${material.key}"),
                            )
                            Text(material.displayName)
                        }
                    }
                }
                2 -> {
                    if (!automaticBadgesConfigured && draft.participantChanges.any { it.kind == "replacement" }) {
                        Text(stringResource(R.string.replacement_badge_unavailable), modifier = Modifier.testTag("replacement-badge-warning"))
                    }
                    RegistrationSummaryRoster(team, draft)
                    Text(stringResource(R.string.received_materials,
                        draft.receivedMaterials.sorted().joinToString().ifEmpty { stringResource(R.string.none) }))
                    if (team.organizerComment.isNotBlank()) {
                        Text(stringResource(R.string.organizer_action_status,
                            stringResource(if (draft.organizerCommentAcknowledged) R.string.completed else R.string.not_completed)))
                    }
                    AutoComment(team, draft)
                    OutlinedTextField(
                        value = draft.freeComment,
                        onValueChange = { updateDraft(draft.copy(freeComment = it)) },
                        label = { Text(stringResource(R.string.volunteer_comment)) },
                        enabled = pendingOperationId == null,
                        modifier = Modifier.fillMaxWidth().onFocusChanged { inputFocused = it.isFocused },
                    )
                    RegistrationStatus(draft)
                }
            }

            if (resultMessage != null) Text(resultMessage!!)
        }
        if (checkInInputMode && keyboardVisible && inputFocused) {
            Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp)) {
                CheckInInputActions(singleButton = false, dismiss = ::dismissInput)
            }
        } else Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = ::back, enabled = !confirming,
                modifier = Modifier.weight(1f).height(registrationActionHeight)) {
                Icon(painterResource(if (step == 0) R.drawable.ic_registration_close else R.drawable.ic_checkin_arrow_back),
                    contentDescription = stringResource(if (step == 0) R.string.close else R.string.back),
                    modifier = Modifier.size(26.dp))
            }
            if (step < 2) {
                Button(
                    onClick = { step++ },
                    enabled = step != 0 || draft.canContinue(team),
                    modifier = Modifier.weight(1f).height(registrationActionHeight),
                ) {
                    Icon(painterResource(R.drawable.ic_registration_arrow_forward),
                        contentDescription = stringResource(R.string.continue_action), modifier = Modifier.size(26.dp))
                }
            } else if (!keyboardVisible || (checkInInputMode && !inputFocused)) {
                Button(
                    onClick = {
                        val operationId = pendingOperationId ?: UUID.randomUUID().toString().also {
                            pendingOperationId = it
                            pendingSourceRevision = team.sourceRevision
                            pendingDraftJson = draftJson
                        }
                        confirming = true
                        resultMessage = null
                        scope.launch {
                            try {
                                val target = team.copy(registrationVersion = baseVersion)
                                val payload = registrationDraftFromJson(pendingDraftJson ?: draftJson)
                                val result = (if (editing) saveChanges else confirmRegistration)(
                                    target.copy(sourceRevision = pendingSourceRevision ?: team.sourceRevision),
                                    operationId,
                                    payload,
                                )
                                if (result.outcome == "accepted") {
                                    onFinished(context.getString(if (editing) R.string.registration_changes_saved else R.string.registration_saved))
                                } else if (result.outcome == "queued_local") {
                                    onFinished(context.getString(R.string.saved_on_device))
                                } else if (result.outcome == "conflict") {
                                    pendingOperationId = null
                                    pendingSourceRevision = null
                                    pendingDraftJson = null
                                    onFinished(context.getString(R.string.registration_conflict, operationReasonLabel(context, result.reason)))
                                } else {
                                    pendingOperationId = null
                                    pendingSourceRevision = null
                                    pendingDraftJson = null
                                    resultMessage = context.getString(R.string.registration_rejected, operationReasonLabel(context, result.reason))
                                }
                            } catch (exception: Exception) {
                                resultMessage = context.getString(R.string.retry_unknown_result, exception.message)
                            } finally {
                                confirming = false
                            }
                        }
                    },
                    enabled = !confirming && draft.canContinue(team) && (!editing || draft != initialDraft),
                    modifier = Modifier.weight(1f).height(registrationActionHeight),
                ) {
                    if (confirming) {
                        Text(stringResource(R.string.saving))
                    } else {
                        Icon(painterResource(R.drawable.ic_registration_check),
                            contentDescription = stringResource(if (editing) R.string.save_registration_changes else R.string.confirm_registration),
                            modifier = Modifier.size(26.dp))
                    }
                }
            }
        }
    }
}

@Composable
private fun ParticipantSlotEditor(
    slotNo: Int,
    originalName: String?,
    change: ParticipantChangeDraft?,
    enabled: Boolean,
    onChange: (ParticipantChangeDraft?) -> Unit,
    onEdit: (ParticipantChangeDraft) -> Unit,
) {
    ParticipantCard(participantStripColor(originalName, change), Modifier.testTag("slot-$slotNo-card")) {
        Text(stringResource(R.string.contestant_original, slotNo,
            originalName ?: stringResource(R.string.empty_value)), style = MaterialTheme.typography.titleMedium)
        if (!originalName.isNullOrBlank()) {
            if (change == null) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ParticipantActionButton(R.drawable.ic_registration_cancel, R.string.will_not_compete,
                        MaterialTheme.colorScheme.error, enabled,
                        Modifier.testTag("slot-$slotNo-absent")) {
                        onEdit(ParticipantChangeDraft(slotNo, "absent"))
                    }
                    ParticipantActionButton(R.drawable.ic_registration_sync_alt, R.string.replace,
                        colorResource(R.color.registration_replacement), enabled,
                        Modifier.testTag("slot-$slotNo-replacement")) {
                        onEdit(ParticipantChangeDraft(slotNo, "replacement"))
                    }
                }
            } else {
                val detail = if (change.kind == "absent") stringResource(R.string.will_not_compete_reason, change.absenceReasonText)
                    else {
                        val name = listOf(change.replacementName, change.replacementSurname)
                            .filter { it.isNotBlank() }.joinToString(" ")
                        val reason = change.replacementReasonText.takeIf { it.isNotBlank() }
                            ?.let { " ($it)" }.orEmpty()
                        stringResource(R.string.replacement_summary, name, reason)
                    }
                Text(detail)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ParticipantActionButton(R.drawable.ic_registration_delete, R.string.cancel_change,
                        MaterialTheme.colorScheme.primary, enabled,
                        Modifier.testTag("slot-$slotNo-delete")) { onChange(null) }
                    ParticipantActionButton(R.drawable.ic_checkin_edit, R.string.edit,
                        MaterialTheme.colorScheme.primary, enabled,
                        Modifier.testTag("slot-$slotNo-edit")) { onEdit(change) }
                }
            }
        }
    }
}

@Composable
internal fun RegisteredTeamSummary(team: Team) {
    val draft = RegistrationDraft(
        participantChanges = team.participantChanges,
        freeComment = team.freeComment,
        receivedMaterials = team.receivedMaterials,
    )
    Column(
        modifier = Modifier.fillMaxWidth().testTag("registered-team-summary"),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        RegistrationSummaryRoster(team, draft, showOldBadgeReminder = false)
        Text(stringResource(R.string.received_materials,
            draft.receivedMaterials.sorted().joinToString().ifEmpty { stringResource(R.string.none) }))
        AutoComment(team, draft)
        Text(stringResource(R.string.volunteer_comment_value,
            draft.freeComment.ifBlank { stringResource(R.string.none) }))
        RegistrationStatus(draft)
    }
}

@Composable
private fun AutoComment(team: Team, draft: RegistrationDraft) {
    val generated = draft.copy(freeComment = "").finalComment(team)
    Text(stringResource(R.string.participant_details, generated.ifEmpty { stringResource(R.string.none) }))
}

@Composable
private fun RegistrationStatus(draft: RegistrationDraft) {
    Text(stringResource(R.string.status_label, stringResource(
        if (draft.status() == "REG WITH COMM") R.string.teams_status_with_comment else R.string.teams_status_registered)))
}

@Composable
private fun RegistrationSummaryRoster(team: Team, draft: RegistrationDraft, showOldBadgeReminder: Boolean = true) {
    team.slots.forEachIndexed { index, slot ->
        val change = draft.changeFor(index + 1)
        ParticipantCard(participantStripColor(slot, change), Modifier.testTag("summary-slot-${index + 1}-card")) {
            Text(stringResource(R.string.contestant_original, index + 1,
                slot ?: stringResource(R.string.empty_value)), style = MaterialTheme.typography.titleMedium)
            if (change != null) {
                val changedColor = if (change.kind == "absent") MaterialTheme.colorScheme.error
                    else colorResource(R.color.registration_replacement)
                val detail = if (change.kind == "absent") {
                    stringResource(R.string.will_not_compete_reason, change.absenceReasonText)
                } else {
                    val name = listOf(change.replacementName, change.replacementSurname)
                        .filter { it.isNotBlank() }.joinToString(" ")
                    stringResource(R.string.replacement_summary, name,
                        change.replacementReasonText.takeIf { it.isNotBlank() }?.let { " ($it)" }.orEmpty())
                }
                Row(verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(painterResource(if (change.kind == "absent") R.drawable.ic_registration_cancel
                        else R.drawable.ic_registration_sync_alt), contentDescription = null,
                        tint = changedColor, modifier = Modifier.size(24.dp))
                    Text(detail)
                }
            }
        }
    }
    if (showOldBadgeReminder && draft.participantChanges.isNotEmpty()) {
        Surface(
            modifier = Modifier.fillMaxWidth().testTag("old-badge-warning"),
            color = colorResource(R.color.registered_team_notice_background),
            shape = RoundedCornerShape(14.dp),
        ) {
            Row(
                modifier = Modifier.padding(16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Icon(
                    painterResource(R.drawable.ic_delivery_warning),
                    contentDescription = null,
                    tint = colorResource(R.color.registered_team_notice_content),
                    modifier = Modifier.size(24.dp),
                )
                Text(
                    stringResource(R.string.remove_old_badge),
                    color = colorResource(R.color.registered_team_notice_content),
                )
            }
        }
    }
}

@Composable
private fun participantStripColor(originalName: String?, change: ParticipantChangeDraft?): Color = when {
    originalName.isNullOrBlank() -> Color.Transparent
    change?.kind == "absent" -> MaterialTheme.colorScheme.error
    change?.kind == "replacement" -> colorResource(R.color.registration_replacement)
    else -> colorResource(R.color.overview_registered)
}

@Composable
private fun ParticipantCard(strip: Color, modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit) {
    Surface(modifier.fillMaxWidth(), color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = RoundedCornerShape(14.dp)) {
        Row(Modifier.height(IntrinsicSize.Min)) {
            Box(Modifier.fillMaxHeight().width(14.dp).background(strip))
            Column(Modifier.weight(1f).padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp),
                content = content)
        }
    }
}

@Composable
private fun ParticipantActionButton(icon: Int, label: Int, activeColor: Color, enabled: Boolean,
    modifier: Modifier = Modifier, onClick: () -> Unit) {
    OutlinedButton(onClick = onClick, enabled = enabled, modifier = modifier.width(80.dp).height(48.dp),
        border = BorderStroke(1.dp, if (enabled) activeColor else MaterialTheme.colorScheme.outlineVariant),
        colors = ButtonDefaults.outlinedButtonColors(contentColor = activeColor)) {
        Icon(painterResource(icon), contentDescription = stringResource(label), modifier = Modifier.size(26.dp))
    }
}

@Composable
private fun ParticipantChangeForm(
    team: Team,
    change: ParticipantChangeDraft,
    checkInInputMode: Boolean,
    onChange: (ParticipantChangeDraft) -> Unit,
    onCancel: () -> Unit,
    onSave: () -> Unit,
) {
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val keyboardVisible = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    var inputFocused by remember { mutableStateOf(false) }
    fun dismissInput() {
        keyboardController?.hide()
        focusManager.clearFocus(force = true)
        inputFocused = false
    }
    Column(Modifier.fillMaxSize().dismissCheckInInputOnBlankTap(checkInInputMode, ::dismissInput)) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(if (change.kind == "absent") R.string.will_not_compete else R.string.replace),
                style = MaterialTheme.typography.headlineSmall)
            Text(stringResource(R.string.team_title, team.number, team.name), style = MaterialTheme.typography.titleLarge)
            Text(team.univ)
            val originalName = team.slots[change.slotNo - 1].orEmpty()
            val strip = if (change.kind == "absent") MaterialTheme.colorScheme.error
                else colorResource(R.color.registration_replacement)
            ParticipantCard(strip, Modifier.testTag("change-original-card")) {
                Text(stringResource(R.string.contestant_original, change.slotNo, originalName),
                    style = MaterialTheme.typography.titleMedium)
            }
            if (change.kind == "replacement") {
                ParticipantCard(Color.Transparent, Modifier.testTag("change-new-card")) {
                    Text(stringResource(R.string.new_contestant), style = MaterialTheme.typography.titleMedium)
                    OutlinedTextField(value = change.replacementName,
                        onValueChange = { onChange(change.copy(replacementName = it)) },
                        label = { Text(stringResource(R.string.new_first_name)) },
                        modifier = Modifier.fillMaxWidth().onFocusChanged { inputFocused = it.isFocused })
                    OutlinedTextField(value = change.replacementSurname,
                        onValueChange = { onChange(change.copy(replacementSurname = it)) },
                        label = { Text(stringResource(R.string.new_surname)) },
                        modifier = Modifier.fillMaxWidth().onFocusChanged { inputFocused = it.isFocused })
                }
            }
            val reason = if (change.kind == "absent") change.absenceReasonText else change.replacementReasonText
            OutlinedTextField(value = reason, onValueChange = { value ->
                onChange(if (change.kind == "absent") change.copy(absenceReasonText = value)
                    else change.copy(replacementReasonText = value))
            }, label = { Text(stringResource(if (change.kind == "absent") R.string.reason_required else R.string.reason_optional)) },
                minLines = 3, modifier = Modifier.fillMaxWidth().onFocusChanged { inputFocused = it.isFocused })
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                (if (change.kind == "absent") listOf(R.string.reason_ill, R.string.reason_will_not_attend, R.string.reason_unknown)
                    else listOf(R.string.reason_approved_replacement, R.string.reason_name_correction)).forEach { presetId ->
                    val preset = stringResource(presetId)
                    OutlinedButton(onClick = {
                        onChange(if (change.kind == "absent") change.copy(absenceReasonText = preset)
                            else change.copy(replacementReasonText = preset))
                    }) { Text(preset) }
                }
            }
        }
        if (checkInInputMode && keyboardVisible && inputFocused) {
            Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp)) {
                CheckInInputActions(singleButton = false, dismiss = ::dismissInput)
            }
        } else Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = onCancel,
                modifier = Modifier.weight(1f).height(registrationActionHeight),
                contentPadding = PaddingValues(0.dp)) {
                Icon(painterResource(R.drawable.ic_registration_close),
                    contentDescription = stringResource(R.string.cancel), modifier = Modifier.size(26.dp))
            }
            Button(onClick = onSave, enabled = change.isValid(),
                modifier = Modifier.weight(1f).height(registrationActionHeight),
                contentPadding = PaddingValues(0.dp)) {
                Icon(painterResource(R.drawable.ic_registration_check),
                    contentDescription = stringResource(R.string.save), modifier = Modifier.size(26.dp))
            }
        }
    }
}
