package global.icpc.rms

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

@Composable
internal fun TeamStateCard(team: Team, enabled: Boolean, offset: Int, forAdmission: Boolean = false) {
    val state = team.state
    if (state == null) {
        Text(stringResource(R.string.team_state_missing))
        return
    }
    var expanded by rememberSaveable(team.id) { mutableStateOf(false) }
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
        if (expanded) state.history.forEach { entry -> TeamEventRow(entry, offset) }
    }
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
