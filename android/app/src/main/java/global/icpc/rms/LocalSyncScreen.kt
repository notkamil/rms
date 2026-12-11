package global.icpc.rms

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.Surface
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.google.gson.JsonParser
import kotlinx.coroutines.launch

internal enum class SyncStateFilter { All, OnDevice, Queued, Accepted, Problems }

internal fun List<OutgoingOperation>.forContest(contestId: String, filter: SyncStateFilter): List<OutgoingOperation> =
    asSequence().filter { it.contestId == contestId && it.targetKind in setOf("team", ADMISSION) }
        .filter { operation -> when (filter) {
            SyncStateFilter.All -> true
            SyncStateFilter.OnDevice -> operation.state in setOf("pending", "sending", "paused", AWAITING_REPLY)
            SyncStateFilter.Queued -> operation.state == "queued"
            SyncStateFilter.Accepted -> operation.state == "accepted"
            SyncStateFilter.Problems -> operation.state in setOf("conflict", "rejected", "blocked", "paused", AWAITING_REPLY)
        } }
        .sortedByDescending(OutgoingOperation::sequenceNo)
        .toList()

internal enum class AcceptedDelivery { Server, Sheets, NewerVersionInSheets }

internal fun acceptedDelivery(operation: OutgoingOperation, serverTeam: Team?): AcceptedDelivery {
    if (operation.state != "accepted" || serverTeam?.sheetsState != "delivered") return AcceptedDelivery.Server
    val root = runCatching { JsonParser.parseString(operation.body).asJsonObject }
        .getOrElse { return AcceptedDelivery.Server }
    val payload = root.getAsJsonObject("payload") ?: root
    val baseVersion = payload.get("base_version")?.asLong
        ?: payload.get("expected_current_version")?.asLong ?: return AcceptedDelivery.Server
    val acceptedVersion = baseVersion + 1
    val currentVersion = serverTeam.registrationVersion ?: return AcceptedDelivery.Server
    if (currentVersion < acceptedVersion) return AcceptedDelivery.Server
    return if (currentVersion > acceptedVersion) AcceptedDelivery.NewerVersionInSheets else AcceptedDelivery.Sheets
}

@Composable
internal fun LocalSyncScreen(identity: InstallationIdentity, contestId: String, contestName: String, refreshTick: Int,
    localState: LocalStateRepository, displayOffsetMinutes: Int = INITIAL_DISPLAY_OFFSET_MINUTES,
    overview: @Composable () -> Unit = {},
    downloadPhase: ManualSyncPhase = ManualSyncPhase.Ready,
    uploadPhase: ManualSyncPhase = ManualSyncPhase.Ready,
    canUpload: Boolean = false,
    onDownload: () -> Unit = {}, onUpload: () -> Unit = {},
    canRegister: Boolean = true,
    onFormStateChange: (Boolean) -> Unit) {
    val operations by localState.operations(identity.id).collectAsState(initial = emptyList())
    val listState = rememberLazyListState()
    val contestOperations = operations.forContest(contestId, SyncStateFilter.All)
    val outstanding = contestOperations.count { it.state !in setOf("accepted", "resolved") }
    var filter by rememberSaveable(contestId) { mutableStateOf(SyncStateFilter.All) }
    var teamNumbers by remember(contestId) { mutableStateOf<Map<String, String>>(emptyMap()) }
    var serverTeams by remember(contestId) { mutableStateOf<Map<String, Team>>(emptyMap()) }
    var materialTypes by remember(contestId) { mutableStateOf<List<MaterialType>>(emptyList()) }
    var lastDownloadAt by remember(identity.id, contestId) { mutableStateOf<Long?>(null) }
    var lastUploadAt by remember(identity.id) { mutableStateOf<Long?>(null) }
    var recoveryOperationId by remember(contestId, canRegister) { mutableStateOf<String?>(null) }
    var selectedOperationId by rememberSaveable(contestId) { mutableStateOf<String?>(null) }
    var resolvingOperationId by rememberSaveable(contestId) { mutableStateOf<String?>(null) }

    val recoveryOperation = recoveryOperationId?.let { id -> operations.firstOrNull { it.operationId == id } }
    if (recoveryOperation != null) {
        RejectedRecoveryScreen(identity, recoveryOperation, localState, onFormStateChange) {
            recoveryOperationId = null
        }
        return
    }

    LaunchedEffect(identity.id, contestId, refreshTick) {
        val snapshot = localState.cachedServerContest(identity.id, contestId)
        val teams = snapshot?.teams.orEmpty()
        serverTeams = teams.associateBy(Team::id)
        teamNumbers = teams.associate { it.id to it.number }
        materialTypes = snapshot?.materialTypes.orEmpty()
    }

    LaunchedEffect(identity.id, contestId, refreshTick, downloadPhase, uploadPhase, operations) {
        lastDownloadAt = localState.lastDownloadAt(identity.id, contestId)
        lastUploadAt = localState.lastUploadAt(identity)
    }

    val selectedOperation = (selectedOperationId ?: resolvingOperationId)
        ?.let { id -> contestOperations.firstOrNull { it.operationId == id } }
    val resolvingOperation = selectedOperation?.takeIf {
        it.operationId == resolvingOperationId && it.state == "conflict"
    }
    if (resolvingOperation != null) {
        ConflictResolutionScreen(identity, resolvingOperation, serverTeams[resolvingOperation.targetId],
            materialTypes, displayOffsetMinutes, localState, canRegister = canRegister,
            onBack = { resolvingOperationId = null; selectedOperationId = resolvingOperation.operationId },
            onQueued = { resolvingOperationId = null; selectedOperationId = null })
        return
    }
    if (selectedOperation != null) {
        OperationDetailScreen(selectedOperation, contestId,
            teamNumbers[selectedOperation.targetId] ?: selectedOperation.targetId,
            serverTeams[selectedOperation.targetId], localState, displayOffsetMinutes,
            onBack = { selectedOperationId = null; resolvingOperationId = null },
            onRecover = if (canRegister) ({ recoveryOperationId = selectedOperation.operationId; selectedOperationId = null }) else null,
            onResolve = { resolvingOperationId = selectedOperation.operationId; selectedOperationId = null })
        return
    }

    val visible = operations.forContest(contestId, filter)
    LazyColumn(Modifier.fillMaxSize(), state = listState,
        contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            Column {
                overview()
                ContestTitle(contestName, topPadding = 8.dp)
                ManualSyncRows(lastDownloadAt, lastUploadAt, displayOffsetMinutes,
                    downloadPhase, uploadPhase, canUpload, onDownload, onUpload)
                Text(stringResource(R.string.local_operations_count, outstanding),
                    modifier = Modifier.padding(horizontal = 16.dp), style = MaterialTheme.typography.titleLarge)
            }
        }
        item { Row(Modifier.padding(horizontal = 16.dp).horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            SyncStateFilter.entries.forEach { option ->
                FilterChip(
                    selected = option == filter,
                    onClick = { filter = option },
                    label = { Text(stringResource(when (option) {
                        SyncStateFilter.All -> R.string.sync_filter_all
                        SyncStateFilter.OnDevice -> R.string.sync_filter_device
                        SyncStateFilter.Queued -> R.string.sync_filter_queued
                        SyncStateFilter.Accepted -> R.string.sync_filter_accepted
                        SyncStateFilter.Problems -> R.string.sync_filter_problems
                    })) },
                )
            }
        } }
        if (visible.isEmpty()) item { Text(stringResource(R.string.no_matching_operations),
            Modifier.padding(horizontal = 16.dp)) }
        items(visible, key = OutgoingOperation::operationId) { operation ->
            Surface(Modifier.fillMaxWidth().padding(horizontal = 16.dp)
                .clickable { selectedOperationId = operation.operationId },
                color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = RoundedCornerShape(14.dp)) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                    Text("${teamNumbers[operation.targetId] ?: operation.targetId} · ${operationActionLabel(operation.kind)}",
                        style = MaterialTheme.typography.titleMedium)
                    OperationStateLine(operation, serverTeams[operation.targetId])
                    Text(displayTime(operation.createdAt, displayOffsetMinutes),
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
