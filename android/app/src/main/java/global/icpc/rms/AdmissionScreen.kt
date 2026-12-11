package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

@Composable
internal fun AdmissionScreen(identity: InstallationIdentity, grant: AccessContest, snapshot: ContestSnapshot,
    operations: List<OutgoingOperation>, offset: Int,
    offline: Boolean = false, send: suspend (AdmissionCard, OutgoingOperation, Boolean) -> DeliveryOutcome) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    val focusManager = LocalFocusManager.current
    var number by rememberSaveable(snapshot.id) { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var success by remember { mutableStateOf<String?>(null) }
    var retry by remember(number) { mutableStateOf<OutgoingOperation?>(null) }
    val teamId = snapshot.findByNumber(number)?.id
    val local = operations.firstOrNull { it.targetKind == ADMISSION && it.contestId == snapshot.id &&
        it.targetId == teamId && it.installationId == identity.id && it.state in setOf("pending", "sending", "paused") }
    val card = snapshot.admissionCard(grant, number, local)
    var error by remember(number, card?.team?.state?.lastSequence) { mutableStateOf<String?>(null) }
    val waiting = retry ?: operations.firstOrNull {
        it.targetKind == ADMISSION && it.contestId == snapshot.id && it.targetId == card?.team?.id &&
            it.installationId == identity.id && it.state == AWAITING_REPLY
    }
    val scroll = rememberScrollState()
    LaunchedEffect(number) {
        if (number.isEmpty()) {
            scroll.scrollTo(0)
            focus.requestFocus()
        } else if (number.length == 3) focusManager.clearFocus()
    }
    BackHandler(enabled = number.isNotEmpty()) {
        if (!busy && waiting == null) number = ""
    }
    fun submit(current: AdmissionCard, saveOffline: Boolean) {
        if (busy || current.ban != null) return
        val command = waiting ?: current.request(identity)
        busy = true
        error = null
        scope.launch {
            try {
                val result = send(current, command, saveOffline)
                when (result.state) {
                    "accepted", "queued_local" -> {
                        success = context.getString(if (result.state == "accepted") R.string.admission_success
                            else R.string.admission_saved, number)
                        number = ""
                    }
                    "rejected" -> {
                        retry = null
                        error = if (result.banReason != null) null else operationReasonLabel(context, result.reason)
                    }
                    else -> retry = command
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (_: Exception) { error = context.getString(R.string.admission_failure) }
            finally { busy = false }
        }
    }
    Column(Modifier.fillMaxSize().padding(horizontal = 18.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Column(Modifier.weight(1f).verticalScroll(scroll), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(grant.name, style = MaterialTheme.typography.titleMedium)
            if (offline || waiting != null && !busy) Text(stringResource(R.string.admission_offline),
                color = MaterialTheme.colorScheme.error)
            if (card == null) {
                TeamNumberInput(number, { success = null; number = it }, focus)
                success?.let { Text(it, color = MaterialTheme.colorScheme.primary) }
                if (number.length == 3) Text(stringResource(R.string.team_not_found, number))
            } else {
                val team = card.team
                Text(stringResource(R.string.team_title, number, team.name), style = MaterialTheme.typography.titleLarge)
                Text(team.univ)
                card.localPassage?.let {
                    Text(stringResource(R.string.admission_pending, identity.displayName, displayTime(it.createdAt, offset)),
                        color = MaterialTheme.colorScheme.error)
                }
                TeamStateCard(team, true, offset, forAdmission = true) { conflictId ->
                    RegistrationConflictClient(identity).load(grant.id, conflictId)
                }
                if (team.organizerComment.isNotBlank()) Text(stringResource(R.string.organizer_comment, team.organizerComment))
                if (card.unregistered) team.slots.forEachIndexed { index, slot ->
                    Text(stringResource(R.string.contestant_slot, index + 1, slot ?: stringResource(R.string.empty_value)))
                } else RegisteredTeamSummary(team)
            }
        }
        if (card != null) {
            if (waiting != null && !busy) Text(stringResource(R.string.admission_unknown), color = MaterialTheme.colorScheme.error)
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (card.ban == null) Button(onClick = { submit(card, offline && waiting == null) }, enabled = !busy,
                modifier = Modifier.fillMaxWidth().heightIn(min = 64.dp).testTag("admit")) {
                Text(stringResource(when {
                    busy -> R.string.admission_wait
                    waiting != null -> R.string.admission_retry
                    offline && card.exception -> R.string.admission_exception_offline
                    offline -> R.string.admission_offline_confirm
                    card.exception -> R.string.admission_exception
                    else -> R.string.admission_confirm
                }), style = MaterialTheme.typography.titleMedium)
            }
            if (waiting != null && card.ban == null && !busy) OutlinedButton(
                onClick = { submit(card, true) }, modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp)) {
                Text(stringResource(R.string.admission_continue))
            }
            if (waiting == null || card.ban != null) TextButton(onClick = { number = "" },
                enabled = !busy, modifier = Modifier.fillMaxWidth()) { Text(stringResource(R.string.cancel)) }
        }
    }
}
