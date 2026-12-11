package global.icpc.rms

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
internal fun TeamStateCard(team: Team, enabled: Boolean, offset: Int, forAdmission: Boolean = false,
    loadConflict: ((String) -> RegistrationConflict)? = null) {
    val state = team.state
    if (state == null) {
        Text(stringResource(R.string.team_state_missing))
        return
    }
    var expanded by rememberSaveable(team.id) { mutableStateOf(false) }
    var selectedConflict by rememberSaveable(team.id) { mutableStateOf<String?>(null) }
    if (loadConflict != null && selectedConflict != null) {
        state.history.firstOrNull { it.conflictId == selectedConflict }?.let { entry ->
            HistoryConflictDialog(team, entry, offset, loadConflict) { selectedConflict = null }
        }
    }
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        HorizontalDivider(Modifier.padding(vertical = 4.dp))
        val ban = state.activeDisqualification
        if (ban != null) {
            Text(stringResource(R.string.team_state_disqualified, ban.reason.orEmpty()),
                style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.error)
        }
        if (state.hasViolation) Text(stringResource(R.string.admission_violation), color = MaterialTheme.colorScheme.error)
        val warning = MaterialTheme.colorScheme.error
        val normal = MaterialTheme.colorScheme.onSurface
        Text(stringResource(if (state.registrationId == null) R.string.team_state_unregistered
            else R.string.team_state_registered),
            color = if (forAdmission && state.registrationId == null) warning else normal)
        val admission = state.latestAdmission
        Text(when {
            admission != null -> stringResource(R.string.team_state_admitted, admission.actorName,
                displayTime(admission.occurredAtMs, offset))
            enabled -> stringResource(R.string.team_state_not_admitted)
            else -> stringResource(R.string.team_state_disabled)
        }, color = if (forAdmission && admission != null) warning else normal)
        if (ban == null) Text(stringResource(R.string.team_state_not_disqualified))
        TextButton(onClick = { expanded = !expanded }, enabled = state.history.isNotEmpty()) {
            Text(stringResource(R.string.team_history_count, state.history.size))
        }
        if (expanded) state.history.forEach { entry ->
            TeamEventRow(entry, offset)
            if (entry.conflictId != null && loadConflict != null) {
                TextButton(onClick = { selectedConflict = entry.conflictId }) {
                    Text(stringResource(R.string.team_history_view_conflict))
                }
            }
        }
    }
}

@Composable
private fun HistoryConflictDialog(team: Team, entry: TeamHistoryEntry, offset: Int,
    loadConflict: (String) -> RegistrationConflict, onClose: () -> Unit) {
    var attempt by remember(entry.id) { mutableIntStateOf(0) }
    var detail by remember(entry.id, attempt) { mutableStateOf<RegistrationConflict?>(null) }
    var failed by remember(entry.id, attempt) { mutableStateOf(false) }
    LaunchedEffect(entry.id, attempt) {
        try {
            detail = withContext(Dispatchers.IO) { loadConflict(requireNotNull(entry.conflictId)) }.also {
                require(it.teamId == team.id && it.operationId == entry.id)
            }
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (_: Exception) { failed = true }
    }
    AlertDialog(onDismissRequest = onClose,
        title = { Text(stringResource(R.string.conflict_review_title)) },
        confirmButton = { TextButton(onClick = onClose) { Text(stringResource(R.string.close)) } },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val loaded = detail
                when {
                    failed -> {
                        Text(stringResource(R.string.team_history_conflict_failed), color = MaterialTheme.colorScheme.error)
                        TextButton(onClick = { attempt++ }) { Text(stringResource(R.string.retry)) }
                    }
                    loaded == null -> Text(stringResource(R.string.team_history_loading_conflict))
                    else -> {
                        Text(stringResource(R.string.team_title, team.number, team.name))
                        loaded.resolvedAt?.let { Text(stringResource(R.string.team_history_resolved, displayIsoTime(it, offset))) }
                        ConflictSnapshot(team, stringResource(R.string.conflict_base), loaded.base)
                        ConflictSnapshot(team, stringResource(R.string.conflict_server), loaded.current)
                        Text(stringResource(R.string.conflict_current_author,
                            loaded.currentAuthor.ifBlank { stringResource(R.string.sync_not_set) }))
                        loaded.currentAcceptedAt?.let { Text(stringResource(R.string.conflict_current_time, displayIsoTime(it, offset))) }
                        ConflictSnapshot(team, stringResource(R.string.team_history_proposed, loaded.author), loaded.proposed)
                    }
                }
            }
        })
}

@Composable
private fun ConflictSnapshot(team: Team, title: String, version: ConflictVersion) {
    HorizontalDivider()
    Text(title, style = MaterialTheme.typography.titleMedium)
    Text(stringResource(R.string.team_history_conflict_version, version.version, version.sourceRevision))
    val draft = version.draft
    Text(draft.copy(freeComment = "").finalComment(team).ifBlank { stringResource(R.string.conflict_no_participant_change) })
    Text(stringResource(R.string.received_materials, draft.receivedMaterials.sorted().joinToString().ifBlank { stringResource(R.string.none) }))
    Text(stringResource(R.string.volunteer_comment_value, draft.freeComment.ifBlank { stringResource(R.string.none) }))
}

@Composable
private fun TeamEventRow(entry: TeamHistoryEntry, offset: Int) {
    val source = when (entry.source) {
        "legacy" -> R.string.team_history_legacy
        "migration" -> R.string.team_history_migration
        "service" -> R.string.team_history_service
        "exception" -> R.string.team_history_exception
        else -> R.string.team_history_action
    }
    val clock = when (entry.timeSource) {
        "migration" -> R.string.team_history_transfer_time
        "device" -> R.string.team_history_device_time
        else -> R.string.team_history_server_time
    }
    HorizontalDivider()
    Text(stringResource(R.string.team_history_pair, stringResource(source), entry.actorName),
        style = MaterialTheme.typography.titleSmall)
    val action = entry.operationKind ?: entry.kind
    Text(if (entry.outcome == null) action else stringResource(R.string.team_history_pair, action, entry.outcome))
    entry.reason?.let { Text(it) }
    Text(stringResource(R.string.team_history_pair, stringResource(clock), displayTime(entry.occurredAtMs, offset)),
        style = MaterialTheme.typography.bodySmall)
    Text(stringResource(R.string.team_history_received, displayTime(entry.receivedAtMs, offset)),
        style = MaterialTheme.typography.bodySmall)
}
