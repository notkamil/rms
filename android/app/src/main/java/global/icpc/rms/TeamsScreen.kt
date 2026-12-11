package global.icpc.rms

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Surface
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException

@Composable
internal fun TeamsScreen(
    config: DevContestConfig,
    cachedSnapshot: suspend (String) -> LocalContestView?,
    loadSnapshot: suspend (DevContestConfig) -> ContestSnapshot,
    confirmRegistration: suspend (DevContestConfig, Team, String, RegistrationDraft) -> ConfirmationResult,
    editRegistration: suspend (DevContestConfig, Team, String, RegistrationDraft) -> ConfirmationResult,
    updateMaterials: suspend (DevContestConfig, Team, String, Set<String>) -> ConfirmationResult,
    editComment: suspend (DevContestConfig, Team, String, String) -> ConfirmationResult,
    onFormStateChange: (Boolean) -> Unit,
    canRegister: Boolean = true,
    displayOffsetMinutes: Int = INITIAL_DISPLAY_OFFSET_MINUTES,
    refreshTick: Int = 0,
    recentOperations: List<OutgoingOperation> = emptyList(),
    overview: @Composable () -> Unit = {},
    downloadPhase: ManualSyncPhase = ManualSyncPhase.Ready,
    onDownload: () -> Unit = {},
) {
    val context = LocalContext.current
    var selectedNumber by rememberSaveable(config.contestId) { mutableStateOf<String?>(null) }
    var query by rememberSaveable(config.contestId) { mutableStateOf("") }
    var filter by rememberSaveable(config.contestId) { mutableStateOf(TeamFilter.All) }
    var snapshot by remember(config.contestId) { mutableStateOf<ContestSnapshot?>(null) }
    var error by remember(config.contestId) { mutableStateOf<String?>(null) }
    var loading by remember(config.contestId) { mutableStateOf(false) }
    var reload by remember(config.contestId) { mutableIntStateOf(0) }
    var appliedRefreshTick by remember(config.contestId) { mutableIntStateOf(refreshTick) }

    LaunchedEffect(config.contestId, reload, selectedNumber, refreshTick, canRegister) {
        if (selectedNumber != null) return@LaunchedEffect
        val cacheOnly = refreshTick != appliedRefreshTick
        appliedRefreshTick = refreshTick
        loading = true
        error = null
        try {
            cachedSnapshot(config.contestId)?.let { cached ->
                snapshot = cached.snapshot
            }
            if (!cacheOnly || snapshot == null) snapshot = loadSnapshot(config)
        } catch (exception: CancellationException) {
            throw exception
        } catch (exception: Exception) {
            error = exception.message ?: context.getString(R.string.snapshot_loading_failed)
        } finally {
            loading = false
        }
    }

    val number = selectedNumber
    if (number != null) {
        TeamSearchScreen(
            config = config,
            canRegister = canRegister,
            displayOffsetMinutes = displayOffsetMinutes,
            loadSnapshot = loadSnapshot,
            confirmRegistration = confirmRegistration,
            editRegistration = editRegistration,
            updateMaterials = updateMaterials,
            editComment = editComment,
            initialTeamNumber = number,
            directoryMode = true,
            onBackToTeams = { onFormStateChange(false); selectedNumber = null; reload++ },
            initialSnapshot = snapshot,
            cachedSnapshot = cachedSnapshot,
            refreshTick = refreshTick,
            onFormStateChange = onFormStateChange,
        )
        return
    }

    val focusManager = LocalFocusManager.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val keyboardVisible = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    fun dismissInput() {
        keyboardController?.hide()
        focusManager.clearFocus()
    }
    LaunchedEffect(keyboardVisible) {
        if (!keyboardVisible) focusManager.clearFocus()
    }
    BackHandler(enabled = keyboardVisible) { dismissInput() }

    val results = snapshot?.searchTeams(query, filter).orEmpty()
    val latestByTeam = recentOperations.filter { it.contestId == config.contestId && it.targetKind == "team" }
        .groupBy(OutgoingOperation::targetId)
        .mapValues { (_, operations) -> operations.maxBy(OutgoingOperation::sequenceNo) }
    Column(Modifier.fillMaxSize().dismissCheckInInputOnBlankTap(true, ::dismissInput)) {
      LazyColumn(Modifier.weight(1f), contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 20.dp),
          verticalArrangement = Arrangement.spacedBy(12.dp)) {
        item {
            Column {
                overview()
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    ContestTitle(config.contestName, downloadPhase, onDownload)
                    if (error != null) Text(stringResource(R.string.sync_error, error!!),
                        Modifier.padding(horizontal = 20.dp), color = MaterialTheme.colorScheme.error)
                    OutlinedTextField(value = query, onValueChange = { query = it },
                        label = { Text(stringResource(R.string.teams_search)) }, singleLine = true,
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp))
                }
            }
        }
        item { Row(Modifier.padding(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TeamFilter.entries.forEach { option -> FilterChip(selected = filter == option,
                onClick = { filter = option }, label = { Text(stringResource(when (option) {
                    TeamFilter.All -> R.string.teams_filter_all
                    TeamFilter.Registered -> R.string.teams_filter_registered
                    TeamFilter.Remaining -> R.string.teams_filter_remaining
                })) }) }
        } }
        if (loading && snapshot == null) item { Text(stringResource(R.string.loading_teams),
            Modifier.padding(horizontal = 20.dp)) }
        if (snapshot != null && results.isEmpty()) item { Text(stringResource(R.string.teams_no_results),
            Modifier.padding(horizontal = 20.dp)) }
        items(results, key = Team::id) { team ->
            Box(Modifier.padding(horizontal = 20.dp)) {
                TeamListCard(team, latestByTeam[team.id]) {
                    dismissInput()
                    selectedNumber = team.number
                }
            }
        }
      }
      if (keyboardVisible) {
          Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp)) {
              CheckInInputActions(singleButton = true, dismiss = ::dismissInput)
          }
      }
    }
}

@Composable
private fun TeamListCard(team: Team, latest: OutgoingOperation?, onOpen: () -> Unit) {
    val registered = team.isLocallyRegistered()
    val withComment = team.freeComment.isNotBlank() || team.participantChanges.isNotEmpty()
    val strip = if (registered) colorResource(if (withComment) R.color.overview_comment_strip else R.color.overview_registered)
        else Color.Transparent
    val problem = latest?.state in setOf("conflict", "rejected", "blocked", "paused") || team.sheetsState == "blocked"
    Surface(Modifier.fillMaxWidth().clickable(onClick = onOpen),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp)) {
        Row(Modifier.height(IntrinsicSize.Min)) {
            Box(Modifier.fillMaxHeight().width(14.dp).then(if (registered) Modifier.background(strip) else Modifier))
            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.Top) {
                Box(Modifier.size(22.dp), contentAlignment = Alignment.Center) {
                    val level = team.deliveryLevel()
                    val icon = when {
                        problem -> R.drawable.ic_delivery_warning
                        level == TeamDeliveryLevel.OnDevice -> R.drawable.ic_delivery_phone
                        level == TeamDeliveryLevel.OnServer -> R.drawable.ic_delivery_server
                        level == TeamDeliveryLevel.InSheets -> R.drawable.ic_delivery_sheets
                        else -> null
                    }
                    if (icon != null) Icon(painterResource(icon),
                        contentDescription = stringResource(if (problem) R.string.recent_state_problem else when (level) {
                            TeamDeliveryLevel.OnDevice -> R.string.recent_state_device
                            TeamDeliveryLevel.OnServer -> R.string.recent_state_server
                            else -> R.string.recent_state_sheets
                        }), tint = when {
                            problem -> MaterialTheme.colorScheme.error
                            level == TeamDeliveryLevel.InSheets -> colorResource(R.color.delivery_sheets)
                            level == TeamDeliveryLevel.OnServer -> MaterialTheme.colorScheme.primary
                            else -> MaterialTheme.colorScheme.onSurfaceVariant
                        }, modifier = Modifier.size(20.dp))
                }
                Spacer(Modifier.width(8.dp))
                Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(stringResource(R.string.team_title, team.number, team.name), style = MaterialTheme.typography.titleMedium)
                    Text(team.univ, style = MaterialTheme.typography.bodyMedium)
                    Text(stringResource(when {
                        !registered -> R.string.teams_not_registered
                        withComment -> R.string.teams_status_with_comment
                        else -> R.string.teams_status_registered
                    }), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
