package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.google.gson.JsonParser
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

internal data class RejectedRecoveryData(
    val kind: String,
    val savedBaseVersion: Long,
    val registration: RegistrationDraft? = null,
    val materials: Set<String>? = null,
    val comment: String? = null,
)

internal fun rejectedRecoveryData(operation: OutgoingOperation): RejectedRecoveryData? {
    val recoverable = (operation.state == "rejected" && operation.reason == "permission_denied") ||
        (operation.state == "blocked" && operation.reason == "predecessor_failed")
    if (!recoverable || operation.targetKind != "team") return null
    return runCatching {
        val root = JsonParser.parseString(operation.body).asJsonObject
        val payload = root.getAsJsonObject("payload") ?: root
        val version = payload.get("base_version")?.asLong ?: error("Missing base version")
        require(version >= 0)
        when (operation.kind) {
            "registration.confirm", "registration.edit" -> RejectedRecoveryData(
                operation.kind, version, registration = registrationDraftFromJson(payload.toString()))
            "materials.update" -> RejectedRecoveryData(operation.kind, version,
                materials = payload.getAsJsonArray("received_materials")?.map { it.asString }?.toSet()
                    ?: error("Missing materials"))
            "registration.comment" -> RejectedRecoveryData(operation.kind, version,
                comment = payload.get("free_comment")?.asString ?: error("Missing comment"))
            else -> null
        }
    }.getOrNull()
}

@Composable
internal fun RejectedRecoveryScreen(
    identity: InstallationIdentity,
    operation: OutgoingOperation,
    localState: LocalStateRepository,
    onFormStateChange: (Boolean) -> Unit,
    onExit: () -> Unit,
) {
    val context = LocalContext.current
    val data = remember(operation.operationId) { rejectedRecoveryData(operation) }
    var snapshot by remember(operation.operationId) { mutableStateOf<ContestSnapshot?>(null) }
    var error by remember(operation.operationId) { mutableStateOf<String?>(null) }
    var formStarted by remember(operation.operationId) { mutableStateOf(false) }
    var refresh by remember(operation.operationId) { mutableStateOf(0) }
    var finishedMessage by remember(operation.operationId) { mutableStateOf<String?>(null) }
    val contestId = requireNotNull(operation.contestId)

    LaunchedEffect(operation.operationId, refresh) {
        snapshot = null
        error = null
        try {
            val current = withContext(Dispatchers.IO) {
                TeamSnapshotClient(identity.serverUrl, identity.secret, false).load(contestId)
            }
            if (current.teams.none { it.id == operation.targetId }) error = context.getString(R.string.recovery_team_missing)
            else snapshot = current
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (exception: Exception) { error = exception.message ?: context.getString(R.string.snapshot_loading_failed) }
    }

    fun close() { onFormStateChange(false); onExit() }
    BackHandler(enabled = !formStarted) { close() }
    val team = snapshot?.teams?.firstOrNull { it.id == operation.targetId }
    if (formStarted && team != null && data != null) {
        val config = DevContestConfig(identity.serverUrl, contestId, snapshot!!.name, identity.secret, true, devRoute = false)
        val finish: (String) -> Unit = { message -> finishedMessage = message; formStarted = false; onFormStateChange(false); refresh++ }
        when (data.kind) {
            "registration.confirm", "registration.edit" -> RegistrationFlow(
                team = team, materialTypes = snapshot!!.materialTypes,
                automaticBadgesConfigured = snapshot!!.automaticBadgesConfigured,
                editing = team.registrationId != null, prefillDraft = data.registration,
                confirmRegistration = { current, id, draft -> localState.confirmRegistration(config, current, id, identity.id, draft, false) },
                saveChanges = { current, id, draft -> localState.confirmRegistration(config, current, id, identity.id, draft, true) },
                onExit = { formStarted = false; onFormStateChange(false) }, onFinished = finish,
            )
            "materials.update" -> LateMaterialsFlow(
                team = team, materialTypes = snapshot!!.materialTypes, prefillKeys = data.materials,
                updateMaterials = { current, id, keys -> localState.updateMaterials(config, current, id, identity.id, keys) },
                onExit = { formStarted = false; onFormStateChange(false) }, onFinished = finish,
            )
            "registration.comment" -> ShortCommentFlow(
                team = team, prefillComment = data.comment,
                saveComment = { current, id, comment -> localState.editComment(config, current, id, identity.id, comment) },
                onExit = { formStarted = false; onFormStateChange(false) }, onFinished = finish,
            )
        }
        return
    }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.recovery_title), style = MaterialTheme.typography.headlineSmall)
        Text(stringResource(R.string.sync_operation_id, operation.operationId), style = MaterialTheme.typography.bodySmall)
        if (data == null) Text(stringResource(R.string.recovery_payload_unavailable), color = MaterialTheme.colorScheme.error)
        if (snapshot == null && error == null) Text(stringResource(R.string.loading_teams))
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        if (team != null && data != null) {
            Text(stringResource(R.string.team_title, team.number, team.name), style = MaterialTheme.typography.titleLarge)
            Text(stringResource(R.string.recovery_version_comparison, data.savedBaseVersion,
                team.registrationVersion ?: 0L))
            Text(stringResource(R.string.recovery_current_state,
                if (team.registrationId == null) stringResource(R.string.teams_not_registered) else stringResource(R.string.team_already_registered)))
            team.slots.forEachIndexed { index, name ->
                Text(stringResource(R.string.contestant_slot, index + 1, name ?: stringResource(R.string.empty_value)))
            }
            Text(stringResource(R.string.recovery_current_materials,
                team.receivedMaterials.sorted().joinToString().ifEmpty { stringResource(R.string.none) }))
            Text(stringResource(R.string.recovery_current_comment,
                team.freeComment.ifBlank { stringResource(R.string.none) }))
            if (team.participantChanges.isNotEmpty()) {
                Text(stringResource(R.string.recovery_current_participants,
                    RegistrationDraft(participantChanges = team.participantChanges).finalComment(team)))
            }
            Text(stringResource(R.string.recovery_saved_payload), style = MaterialTheme.typography.labelMedium)
            Text(operation.body, style = MaterialTheme.typography.bodySmall)
            Text(stringResource(R.string.recovery_review_notice))
            finishedMessage?.let { Text(it, color = MaterialTheme.colorScheme.primary) }
            val ban = team.registrationBan
            val canEdit = ban == null && (data.registration != null || team.registrationId != null)
            Button(enabled = canEdit, onClick = { formStarted = true; onFormStateChange(true) }) {
                Text(stringResource(R.string.recovery_open_form))
            }
            if (ban != null) Text(stringResource(R.string.team_state_disqualified, ban.reason.orEmpty()),
                color = MaterialTheme.colorScheme.error)
            else if (!canEdit) Text(stringResource(R.string.recovery_needs_registration))
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(onClick = ::close) { Text(stringResource(R.string.back)) }
            OutlinedButton(onClick = { refresh++ }) { Text(stringResource(R.string.refresh_snapshot)) }
        }
    }
}
