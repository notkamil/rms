package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.AlertDialog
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
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import java.util.UUID

@Composable
internal fun ShortCommentFlow(
    team: Team,
    checkInInputMode: Boolean = false,
    prefillComment: String? = null,
    saveComment: suspend (Team, String, String) -> ConfirmationResult,
    onExit: () -> Unit,
    onFinished: (String) -> Unit,
) {
    val context = LocalContext.current
    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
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
    val scope = rememberCoroutineScope()
    val baseVersion = remember(team.id) { requireNotNull(team.registrationVersion) }
    var comment by remember(team.id, prefillComment) { mutableStateOf(prefillComment ?: team.freeComment) }
    var pendingId by remember(team.id) { mutableStateOf<String?>(null) }
    var pendingComment by remember(team.id) { mutableStateOf<String?>(null) }
    var saving by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var discardPrompt by remember { mutableStateOf(false) }
    fun cancel() {
        if (pendingId != null || comment != team.freeComment) discardPrompt = true else onExit()
    }
    BackHandler { if (!saving) {
        if (checkInInputMode && keyboardVisible) dismissInput() else cancel()
    } }
    if (discardPrompt) {
        AlertDialog(
            onDismissRequest = { discardPrompt = false },
            title = { Text(stringResource(R.string.discard_unsaved_form_title)) },
            text = { Text(stringResource(R.string.discard_unsaved_form_body)) },
            confirmButton = { TextButton(onClick = { discardPrompt = false; onExit() }) {
                Text(stringResource(R.string.discard_draft))
            } },
            dismissButton = { TextButton(onClick = { discardPrompt = false }) {
                Text(stringResource(R.string.keep_editing))
            } },
        )
    }
    Column(Modifier.fillMaxSize().dismissCheckInInputOnBlankTap(checkInInputMode, ::dismissInput)
        .padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.edit_comment_title, team.number), style = MaterialTheme.typography.headlineSmall)
        Text(stringResource(R.string.team_title, team.number, team.name))
        OutlinedTextField(
            value = comment,
            onValueChange = { comment = it },
            label = { Text(stringResource(R.string.general_volunteer_comment)) },
            minLines = 3,
            enabled = pendingId == null,
            modifier = Modifier.fillMaxWidth().onFocusChanged { inputFocused = it.isFocused },
        )
        Text(stringResource(R.string.technical_comment_read_only))
        if (message != null) Text(message!!)
        if (checkInInputMode && keyboardVisible && inputFocused) {
            CheckInInputActions(singleButton = false, dismiss = ::dismissInput)
        } else Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            OutlinedButton(onClick = ::cancel, enabled = !saving) { Text(stringResource(R.string.cancel)) }
            Button(
                onClick = {
                    val id = pendingId ?: UUID.randomUUID().toString().also {
                        pendingId = it
                        pendingComment = comment
                    }
                    saving = true
                    message = null
                    scope.launch {
                        try {
                            val result = saveComment(team.copy(registrationVersion = baseVersion), id, pendingComment ?: comment)
                            when (result.outcome) {
                                "accepted" -> onFinished(context.getString(R.string.comment_saved))
                                "queued_local" -> onFinished(context.getString(R.string.saved_on_device))
                                "conflict" -> onFinished(context.getString(R.string.comment_conflict, operationReasonLabel(context, result.reason)))
                                else -> {
                                    pendingId = null
                                    pendingComment = null
                                    message = context.getString(R.string.comment_rejected, operationReasonLabel(context, result.reason))
                                }
                            }
                        } catch (exception: Exception) {
                            message = context.getString(R.string.retry_unknown_result, exception.message)
                        } finally {
                            saving = false
                        }
                    }
                },
                enabled = !saving && (pendingId != null || comment.trim() != team.freeComment.trim()),
            ) { Text(stringResource(if (saving) R.string.saving else R.string.save)) }
        }
    }
}
